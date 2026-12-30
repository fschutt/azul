//! The typed model of the registry's tables (planning/architecture.md section 5.3 "Registry:
//! accounts, members, devices", section 5.13 "the lockdown log", section 2.4 "the metadata group
//! and the session plane"; build unit S9, lane W1-S9a).
//!
//! One struct per table, one typed field per column, declared by one macro that also declares the
//! column list ([`REGISTRY_COLUMNS`]) and the canonical byte form of each row (`canon`): a field
//! cannot be added to a row without becoming a column and a part of the state digest.
//!
//! | struct | table | what |
//! |---|---|---|
//! | [`AccountRow`] | `reg_account` | the account: kind, state, holds, ban, entitlement, quota, policy |
//! | [`MemberRow`] | `reg_member` | a person or an app in an account (and an app's facts) |
//! | [`DeviceRow`] | `reg_device` | a device: keys, state, enrollment hold, last seen, the credential it got last |
//! | [`InvitationRow`] | `reg_invitation` | a paid plan that waits for the first who shows its secret |
//! | [`RevocationRow`] | `reg_revocation` | a revoked device, member or key epoch |
//! | [`LogLine`] | `reg_account_log` | one line of an account's bounded log (the old lockdown log) |
//! | [`KeyEpochRow`] | `reg_key_epoch` | a metadata group's identity or credential key, sealed to the voters |
//! | [`GroupRow`] | `reg_group` | a user group: kind, state, end day, sealed name, key epoch (modelled for the schema list; the team-log glue writes it) |
//! | [`GroupMemberRow`] | `reg_group_member` | one person or app in one group, with the role in the group and an end day |
//! | [`GroupPolicyRow`] | `reg_group_policy` | what a group makes stricter, as the opaque bytes of a policy patch |
//!
//! "Times are day starts (D37) except where a column says otherwise": every time column is a
//! `DayStart` except `reg_device.hold_until` (exact, "the enrollment hold", section 5.3) and the
//! windows of the replicated key state. DRIFT D-1 and D-3 of the brief: the columns the plan does
//! not list are the additions named in `columns` and in the drift register
//! (`delta/W1S9A.tsv`).
//!
//! No row holds key material: a key column is a PUBLIC key, everything secret is a [`SealedBlob`]
//! (sealed to the voters or to a member) and the registry never opens it (QUALITY rule 26). Every
//! public key is a bundle of a classical and a post-quantum key of one suite (suite 3: Ed25519 with
//! ML-DSA-87 to check a signature, P-384 with ML-KEM-1024 to seal to), so a row of a device holds
//! 4,291 bytes of keys. The one key that stands alone is the optional key inside a device's security
//! chip (`hardware_key`): it signs besides the bundle, never instead of it.

use core::fmt;

use azlin_contract::ReadOnlyWhy;
use azlin_keys::Span;
use azlin_regbase::{
    verify_key_proof, AccountId, AccountKind, AccountRole, AsksFrom, BoundError, ClientVersion,
    CredentialNonce, DayStart, DeviceId, Exporter, Features, HardwareKey, KeyEpoch, KeyProof,
    LeaderTime, MemberId, MemberKind, MetaGroupId, PolicyEpoch, ProofError, ProofKeys, RegionId,
    RegionSet, SealPublic, SealedBlob, SignedBytes, SignerPublic, SmallText, StrongColumns,
    UserGroupId, VoterId,
};
use azlin_seams::{ByteCount, Hash48, RestoreEpoch};

use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;
use crate::policy::{AccountPolicy, PolicyRest};

/// The longest [`AppScopes`], in bytes: 1,024 names of 48 letters, each with its line end. An entry of the team log names no more.
pub const APP_SCOPES_MAX_LEN: usize = 1_024 * 49;

/// The most voters of a metadata group (a Raft group of this size is the practical limit).
pub const VOTERS_MAX: usize = 15;

/// The most sealed blobs of a key epoch row: one per voter.
pub const KEY_SEALED_MAX: usize = VOTERS_MAX;

// ---- closed sets -------------------------------------------------------------------------------

closed_enum! {
    /// The state of an account (planning/architecture.md section 5.3 `state`: writable, read-only,
    /// locked, deleting (the 14-day cool-off, 5.17), archived). The WHY of a read-only account is
    /// [`Holds`].
    ///
    /// Caller: `AccountRow::state`; S9b, S9d (the lifecycle), S9g (`account_access`).
    AccountState, "account state", {
        /// Reads and writes.
        Writable = 0 => "writable",
        /// Reads and deletes, no writes (see the holds).
        ReadOnly = 1 => "read_only",
        /// Nothing is served: the days of a ban are over.
        Locked = 2 => "locked",
        /// In the cool-off before its deletion: reads only.
        Deleting = 3 => "deleting",
        /// The operator has marked it: nothing is served, and its files may lie in offline storage.
        Archived = 4 => "archived",
    }
}

closed_enum! {
    /// Whether the operator has closed an account because the wrong person may be in it.
    ///
    /// Example: Emil's only laptop is stolen, and he does not have his paper at hand. He writes to the operator, who closes the account: the
    /// thief reads no more file. Emil comes back with the paper later, and the operator opens it again.
    ///
    /// Caller: `AccountRow::door`; whoever asks what an account lets its people do.
    AccountDoor, "account door", {
        /// Its state and its holds say what it takes.
        Open = 0 => "open",
        /// No device, no app and no link reads or writes any of it. Only a way back opens: a paper, or two contacts.
        Closed = 1 => "closed",
    }
}

closed_enum! {
    /// The state of a member (planning/architecture.md section 5.3 `reg_member.state`).
    ///
    /// Caller: `MemberRow::state`; S9b (a suspended or removed member gets no credential), S9c.
    MemberState, "member state", {
        /// A member entry exists, the person has not been invited yet.
        Pending = 0 => "pending",
        /// Invited: the invite is out.
        Invited = 1 => "invited",
        /// A member in good standing.
        Active = 2 => "active",
        /// Suspended: no credentials until reinstated.
        Suspended = 3 => "suspended",
        /// Removed from the account.
        Removed = 4 => "removed",
    }
}

closed_enum! {
    /// What a user group is for (planning/architecture.md section 5.3 `reg_group.kind`).
    ///
    /// Caller: `GroupRow::kind`; the team-log glue (S9-int).
    GroupKind, "group kind", {
        /// A working group: in a department or a team, or on the top level.
        Team = 0 => "team",
        /// A department: on the top level or in a department.
        Department = 1 => "department",
        /// A project: holds no group, may take guests, may end.
        Project = 2 => "project",
        /// Every active member who is not a guest. One per account.
        Everyone = 3 => "everyone",
    }
}

closed_enum! {
    /// Whether a user group takes new members (planning/architecture.md section 5.3
    /// `reg_group.state`).
    ///
    /// Caller: `GroupRow::state`; the team-log glue (S9-int).
    GroupState, "group state", {
        /// Takes members.
        Active = 0 => "active",
        /// Takes no new member, keeps its keys, can be restored.
        Archived = 1 => "archived",
    }
}

closed_enum! {
    /// The role of a member in one user group (planning/architecture.md section 5.3
    /// `reg_group_member.role`). It is not the account role: an admin or owner of a group acts on
    /// the group and every group below it.
    ///
    /// Caller: `GroupMemberRow::role`; the team-log glue (S9-int).
    GroupRole, "group role", {
        /// Is in the group.
        Member = 0 => "member",
        /// Also adds and removes people and makes groups inside.
        Admin = 1 => "admin",
        /// Also names admins and owners, archives and deletes.
        Owner = 2 => "owner",
    }
}

closed_enum! {
    /// The state of a device (planning/architecture.md section 5.3 `reg_device.state`: pending (in
    /// its hold), active, revoked).
    ///
    /// Caller: `DeviceRow::state`; S9b, S9c, S9g.
    DeviceState, "device state", {
        /// In its enrollment hold (or not approved yet).
        Pending = 0 => "pending",
        /// Active.
        Active = 1 => "active",
        /// Revoked: it gets nothing and learns it.
        Revoked = 2 => "revoked",
    }
}

closed_enum! {
    /// How a device was enrolled (planning/architecture.md section 5.3 `enrolled_by`: own device,
    /// quorum, recovery code). The words are those of the team log (`azlin_teamlog::EnrolledBy::word`).
    ///
    /// Caller: `DeviceRow::enrolled_by`; S9c (the hold applies to quorum and recovery).
    EnrolledBy, "enrolled by", {
        /// Approved by another device of the same person: no hold.
        OwnDevice = 0 => "own_device",
        /// Approved by a quorum of admins: the hold applies.
        Quorum = 1 => "quorum",
        /// Brought in with the printed code: the hold applies.
        Code = 2 => "code",
        /// Brought in with the help of two contacts: the hold applies.
        Contacts = 3 => "contacts",
        /// The device that opened the account.
        Genesis = 4 => "genesis",
        /// The first device of somebody who was invited.
        Invite = 5 => "invite",
    }
}

closed_enum! {
    /// The kind of device evidence (planning/architecture.md section 5.3 `evidence`: "device
    /// evidence kind: MDM certificate tied to the inventory").
    ///
    /// Caller: `DeviceRow::evidence`; S9c.
    DeviceEvidence, "device evidence", {
        /// A certificate of the company's device management, tied to its inventory.
        MdmCertificate = 0 => "mdm_certificate",
    }
}

closed_enum! {
    /// Why a device, a member or a key was revoked (planning/
    /// architecture.md section 5.3 `reg_revocation.reason`). A closed set:
    /// DRIFT X-DELTA-W1S9A-8 (the words are the ones the units' briefs use; an addition is a
    /// request to this lane).
    ///
    /// Caller: `RevocationRow::reason`; S9c, S9d, S9f.
    RevokeReason, "revoke reason", {
        /// An enrollment nobody approved.
        NeverApproved = 0 => "never_approved",
        /// An enrollment cancelled by an admin or the person's device.
        Cancelled = 1 => "cancelled",
        /// The device was removed.
        DeviceRemoved = 2 => "device_removed",
        /// The member was removed.
        MemberRemoved = 3 => "member_removed",
        /// A key is compromised.
        Compromised = 4 => "compromised",
        /// It was out already when the storage came back from an older copy, by the list beside the copies
        /// ([`crate::restore::out`]). The team log of the copy can still call it active.
        BeforeRestore = 5 => "before_restore",
    }
}

closed_enum! {
    /// What a line of an account's log says (planning/architecture.md section 4.1 "the lockdown
    /// log" moved into the registry). A closed set of words; the detail of a line is a
    /// [`SmallText`] from a list of the writing unit. DRIFT X-DELTA-W1S9A-8.
    ///
    /// Caller: `LogLine::action`; S9b, S9c, S9d, S9f.
    LogAction, "log action", {
        /// Nobody has paid for the account, and it went read-only.
        ReadOnly = 0 => "read_only",
        /// Somebody has paid, and it is writable again.
        Unlocked = 2 => "unlocked",
        /// The operator banned the account.
        Ban = 3 => "ban",
        /// A ban's grace ended and the account was locked.
        BanLocked = 4 => "ban_locked",
        /// The ban was lifted.
        Unban = 5 => "unban",
        /// A device was added.
        DeviceAdd = 6 => "device_add",
        /// A device was removed.
        DeviceRemove = 7 => "device_remove",
        /// A member was removed.
        MemberRemove = 8 => "member_remove",
        /// The account's deletion was requested.
        DeleteRequested = 9 => "delete_requested",
        /// The account's deletion was cancelled.
        DeleteCancelled = 10 => "delete_cancelled",
        /// The account was archived.
        Archived = 11 => "archived",
        /// An archived account was restored.
        ArchiveRestored = 12 => "archive_restored",
        /// The operator set or cleared a hold.
        OperatorHold = 13 => "operator_hold",
    }
}

closed_enum! {
    /// Which of a metadata group's keys (planning/architecture.md section 2.4: the long-lived
    /// identity key and the rotating credential key it certifies).
    ///
    /// Caller: `KeyEpochRow::kind`, `RevocationSubject::KeyEpoch`; S9f.
    KeyKind, "key kind", {
        /// The group's long-lived identity key.
        Identity = 0 => "identity",
        /// The credential key, rotated every 30 days.
        Credential = 1 => "credential",
    }
}

closed_enum! {
    /// Where a key is in its life (planning/architecture.md section 2.4: it is staged, tried, made
    /// active, stays valid one more period, then retires).
    ///
    /// Caller: `KeyEpochRow::state`; S9f.
    KeyState, "key state", {
        /// Made and certified, not tried yet.
        Staged = 0 => "staged",
        /// Tried by the leader (a read, a signature, a handshake): ready to be activated.
        Probed = 1 => "probed",
        /// The key credentials are signed with.
        Active = 2 => "active",
        /// The key before the active one: still valid for one more period.
        Previous = 3 => "previous",
        /// Past its overlap: its sealed blobs are wiped.
        Retired = 4 => "retired",
        /// Revoked.
        Revoked = 5 => "revoked",
    }
}

closed_enum! {
    /// Why a key could not be used (planning/architecture.md section 1.4 rule 9: "new credentials
    /// are tested before they are used ... the failure shows in the status line"). DRIFT
    /// X-DELTA-W1S9A-8.
    ///
    /// Caller: `KeyEpochRow::failure`; S9f.
    KeyFailure, "key failure", {
        /// The identity key's certificate was refused.
        CertificateRefused = 0 => "certificate_refused",
        /// A probe signature could not be made.
        SignFailed = 1 => "sign_failed",
        /// A probe signature did not verify.
        VerifyFailed = 2 => "verify_failed",
        /// A sealed blob could not be opened by its voter.
        SealOpenFailed = 3 => "seal_open_failed",
        /// The probe did not finish in time.
        ProbeTimedOut = 4 => "probe_timed_out",
        /// Another failure.
        Other = 5 => "other",
    }
}

// ---- small value types of the rows -------------------------------------------------------------

/// Why an account takes no writes: a small set of the reasons of `azlin_contract::ReadOnlyWhy`
/// (planning/architecture.md section 5.3 `state`; DRIFT D-3). A bit set indexed by the position of
/// the reason in `ReadOnlyWhy::ALL` (the enum has no `Ord`, so there is no `BTreeSet`); it iterates
/// in the order of `ALL`. `ReadOnlyWhy::Unknown` is never a hold.
///
/// Caller: `AccountRow::holds`; S9b and S9g (`account_access`), S9d (the lifecycle sets and clears
/// them).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Holds(u8);

impl Holds {
    /// No hold.
    pub const fn empty() -> Holds {
        Holds(0)
    }

    /// The bit of a reason; `None` for `ReadOnlyWhy::Unknown`, which is no hold.
    fn bit(why: ReadOnlyWhy) -> Option<u8> {
        let position = ReadOnlyWhy::ALL
            .iter()
            .position(|candidate| *candidate == why)?;
        // there are five reasons: the position always fits a shift of a byte
        1u8.checked_shl(position as u32)
    }

    /// Whether the reason is held.
    pub fn contains(self, why: ReadOnlyWhy) -> bool {
        Holds::bit(why).is_some_and(|bit| self.0 & bit != 0)
    }

    /// These holds plus `why`; `None` for `ReadOnlyWhy::Unknown`.
    pub fn with(self, why: ReadOnlyWhy) -> Option<Holds> {
        Holds::bit(why).map(|bit| Holds(self.0 | bit))
    }

    /// These holds without `why` (`Unknown` is never held, so nothing changes for it).
    pub fn without(self, why: ReadOnlyWhy) -> Holds {
        match Holds::bit(why) {
            Some(bit) => Holds(self.0 & !bit),
            None => self,
        }
    }

    /// Whether there is no hold.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The held reasons, in the order of `ReadOnlyWhy::ALL`.
    pub fn iter(self) -> impl Iterator<Item = ReadOnlyWhy> {
        ReadOnlyWhy::ALL
            .into_iter()
            .filter(move |why| self.contains(*why))
    }

    /// The bit set as a byte (the canonical form).
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// The holds of a byte; `None` when it has a bit that is no reason.
    pub fn from_bits(bits: u8) -> Option<Holds> {
        let all = ReadOnlyWhy::ALL
            .iter()
            .enumerate()
            .fold(0u8, |mask, (position, _)| mask | (1 << position));
        if bits & !all == 0 {
            Some(Holds(bits))
        } else {
            None
        }
    }
}

impl fmt::Debug for Holds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.iter().map(ReadOnlyWhy::as_str))
            .finish()
    }
}

impl Canon for Holds {
    fn put(&self, w: &mut Writer) {
        w.u8(self.0);
    }

    fn get(r: &mut Reader<'_>) -> Result<Holds, CanonError> {
        Holds::from_bits(r.u8()?).ok_or(CanonError::BadValue("Holds"))
    }
}

/// The names of the apps that a principal may sign for, in order, each with a line end. Example: `azmail`
/// and `ci` are the bytes `azmail\nci\n`. The team log has the same names in its state; this is the copy that
/// is shown. At most [`APP_SCOPES_MAX_LEN`] bytes. `Debug` prints the length only.
///
/// Caller: `AppFacts::apps`; S9b (`GrantFacts.scopes`), S9g (`AppScopeWidened`).
#[derive(Clone, PartialEq, Eq)]
pub struct AppScopes(Vec<u8>);

impl AppScopes {
    /// The scopes' bytes; refused above [`APP_SCOPES_MAX_LEN`].
    pub fn new(bytes: Vec<u8>) -> Result<AppScopes, BoundError> {
        if bytes.len() > APP_SCOPES_MAX_LEN {
            return Err(BoundError::TooLong {
                what: "AppScopes",
                len: bytes.len(),
                max: APP_SCOPES_MAX_LEN,
            });
        }
        Ok(AppScopes(bytes))
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for AppScopes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AppScopes(len {})", self.0.len())
    }
}

impl Canon for AppScopes {
    fn put(&self, w: &mut Writer) {
        w.blob(&self.0);
    }

    fn get(r: &mut Reader<'_>) -> Result<AppScopes, CanonError> {
        AppScopes::new(r.blob(APP_SCOPES_MAX_LEN)?.to_vec())
            .map_err(|_| CanonError::BadValue("AppScopes"))
    }
}

/// Who did what in a log line: the member or device that authorized it, the operator, or the tick.
///
/// Caller: `LogLine::by`; S9b to S9f.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LogActor {
    /// A member.
    Member(MemberId),
    /// A device.
    Device(DeviceId),
    /// The operator (a signed operator row).
    Operator,
    /// The system: a tick or a transition no person asked for.
    System,
}

impl Canon for LogActor {
    fn put(&self, w: &mut Writer) {
        match self {
            LogActor::Member(member) => {
                w.u8(0);
                member.put(w);
            }
            LogActor::Device(device) => {
                w.u8(1);
                device.put(w);
            }
            LogActor::Operator => w.u8(2),
            LogActor::System => w.u8(3),
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<LogActor, CanonError> {
        match r.u8()? {
            0 => Ok(LogActor::Member(MemberId::get(r)?)),
            1 => Ok(LogActor::Device(DeviceId::get(r)?)),
            2 => Ok(LogActor::Operator),
            3 => Ok(LogActor::System),
            _ => Err(CanonError::BadTag("LogActor")),
        }
    }
}

/// What a revocation is about (planning/architecture.md section 5.3 `reg_revocation`): a device, a member, or a key epoch of a
/// metadata group. Ordered by kind, then by id: the order of the digest.
///
/// A single credential has no row here. It ends when its device asks for the next one, and it ends with the device, the member or the
/// account.
///
/// Caller: `RevocationRow::subject`, `RegistryRead::revocation`; S9c, S9f, S9g.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RevocationSubject {
    /// A device.
    Device(DeviceId),
    /// A member of an account.
    Member(AccountId, MemberId),
    /// A key epoch of a metadata group.
    KeyEpoch(MetaGroupId, KeyEpoch),
}

impl Canon for RevocationSubject {
    fn put(&self, w: &mut Writer) {
        match self {
            RevocationSubject::Device(device) => {
                w.u8(0);
                device.put(w);
            }
            RevocationSubject::Member(account, member) => {
                w.u8(1);
                account.put(w);
                member.put(w);
            }
            RevocationSubject::KeyEpoch(group, epoch) => {
                w.u8(2);
                group.put(w);
                epoch.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<RevocationSubject, CanonError> {
        match r.u8()? {
            0 => Ok(RevocationSubject::Device(DeviceId::get(r)?)),
            1 => Ok(RevocationSubject::Member(
                AccountId::get(r)?,
                MemberId::get(r)?,
            )),
            2 => Ok(RevocationSubject::KeyEpoch(
                <MetaGroupId as Canon>::get(r)?,
                <KeyEpoch as Canon>::get(r)?,
            )),
            _ => Err(CanonError::BadTag("RevocationSubject")),
        }
    }
}

/// The voters of the metadata group, sorted and without duplicates: replicated state the apply
/// reads (planning/architecture.md section 2.4; DRIFT D-5: voters hold different map epochs at the
/// same log index, so the voter set is state of the group, not of a node's map).
///
/// Caller: `RegistryRead::voters`, `Change::PutVoters`; S9f (the sealed blobs name the voters),
/// S9i.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
pub struct VoterSet(Vec<VoterId>);

impl VoterSet {
    /// The set of these voters: sorted and deduplicated; refused above [`VOTERS_MAX`].
    pub fn new(mut voters: Vec<VoterId>) -> Result<VoterSet, BoundError> {
        voters.sort();
        voters.dedup();
        if voters.len() > VOTERS_MAX {
            return Err(BoundError::TooMany {
                what: "VoterSet",
                count: voters.len(),
                max: VOTERS_MAX,
            });
        }
        Ok(VoterSet(voters))
    }

    /// No voter.
    pub const fn empty() -> VoterSet {
        VoterSet(Vec::new())
    }

    /// The voters in order.
    pub fn as_slice(&self) -> &[VoterId] {
        &self.0
    }

    /// Whether `voter` is in the set.
    pub fn contains(&self, voter: VoterId) -> bool {
        self.0.binary_search(&voter).is_ok()
    }

    /// The number of voters.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the set is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for VoterSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|voter| voter.get()))
            .finish()
    }
}

impl Canon for VoterSet {
    fn put(&self, w: &mut Writer) {
        self.0.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<VoterSet, CanonError> {
        let voters = Vec::<VoterId>::get(r)?;
        let set = VoterSet::new(voters.clone()).map_err(|_| CanonError::BadValue("VoterSet"))?;
        if set.as_slice() != voters.as_slice() {
            return Err(CanonError::BadValue("VoterSet"));
        }
        Ok(set)
    }
}

// ---- the facts of an app principal -------------------------------------------------------------

canon_struct! {
    /// What a device named when it asked for its last credential, and which one it got. No key, no address
    /// and no network stands here.
    ///
    /// Example: the row says "named 4, gave 5". A question that names 5 comes from the computer that has got
    /// the answer. One that names 4 comes from a computer that has not got it.
    ///
    /// Caller: `DeviceRow::last_given`; `session::last`.
    pub struct LastGiven {
        /// The credential that the last question named; `None`: it named none.
        pub named: Option<CredentialNonce>,
        /// The number of that question. The device counts how often it has asked with the same `named`.
        pub attempt: u32,
        /// The credential that was given for it.
        pub gave: CredentialNonce,
        /// How often the registry had been restored from a backup by then. After another restore the row says
        /// nothing about what the device has: the credentials given out since that backup are not in it.
        pub restores: RestoreEpoch,
        /// The credentials that never reached the device, as far as its later questions say, the newest one
        /// last. They open nothing any more. At most [`MAX_LOST`](crate::session::last::MAX_LOST).
        pub lost: Vec<LostCredential>,
    }
}

canon_struct! {
    /// A credential whose answer was lost on its way to the device.
    ///
    /// Caller: [`LastGiven::lost`].
    pub struct LostCredential {
        /// Which one.
        pub credential: CredentialNonce,
        /// The day on which the device asked again.
        pub on: DayStart,
    }
}

canon_struct! {
    /// The facts only an app principal has (planning/architecture.md section 5.3 `reg_member`:
    /// "For `kind = app`: `app_name`, `scopes`, `expires_at`, `attestation_policy`"). Its name is sealed in
    /// the team log, so no server knows it.
    ///
    /// Caller: `MemberRow::app`; S9b (an expired principal is refused), S9g (scopes only narrow).
    pub struct AppFacts {
        /// The apps in whose name it may sign entries, as its invitation in the team log says.
        pub apps: AppScopes,
        /// The day the principal expires; `None`: it has no end.
        pub expires_at: Option<DayStart>,
        /// What the app must attest, if anything (a word of the attestation units).
        pub attestation_policy: Option<SmallText>,
    }
}

// ---- the tables --------------------------------------------------------------------------------

registry_tables! {
    /// A row of `reg_account` (planning/architecture.md section 5.3): one account.
    ///
    /// Caller: `RegistryRead::account`, `Change::PutAccount`; every unit of the registry.
    table "reg_account", pub struct AccountRow {
        /// `account_id`: "contract 4 aliases today's `DriveId`".
        pub account: AccountId => ["account_id" NotATime Id],
        /// `kind`: personal, family, team, business.
        pub kind: AccountKind => ["kind" NotATime Word],
        /// `meta_group`: which metadata group holds it (one today).
        pub meta_group: MetaGroupId => ["meta_group" NotATime Id],
        /// `region`: data residency; `None`: the cluster default.
        pub region: Option<RegionId> => ["region" NotATime Word],
        /// `state`: writable, read-only, locked, deleting, archived.
        pub state: AccountState => ["state" NotATime Word],
        /// ADDITION (D-3): why the account takes no writes (the reasons of `ReadOnlyWhy`).
        pub holds: Holds => ["holds" NotATime Word],
        /// `ban_until`: an operator ban: refresh refuses from that day.
        pub ban_until: Option<DayStart> => ["ban_until" DayStart Time],
        /// `links_disabled`: public links paused after reports, until the operator switches them back on.
        pub links_disabled: bool => ["links_disabled" NotATime Flag],
        /// `door`: whether the operator has closed the account for everybody.
        pub door: AccountDoor => ["door" NotATime Word],
        /// `opaque_setup`: the account's own OPAQUE server setup, sealed to the voters.
        pub opaque_setup: Option<SealedBlob> => ["opaque_setup" NotATime Sealed],
        /// `entitlement`: the latest entitlement, signed by the payments key.
        pub entitlement: Option<SignedBytes> => ["entitlement" NotATime Signed],
        /// ADDITION (D-3): the entitlement's version (the higher wins).
        pub entitlement_version: u64 => ["entitlement_version" NotATime Count],
        /// ADDITION (D-3): the day the paid period ends.
        pub period_until: Option<DayStart> => ["period_until" DayStart Time],
        /// `quota_bytes`: from the entitlement.
        pub quota: ByteCount => ["quota_bytes" NotATime Count],
        /// ADDITION (D-3): what the account held when it stopped taking files ([`crate::account::held`]); `None`: it
        /// takes them.
        pub held: Option<ByteCount> => ["held_bytes" NotATime Count],
        /// `seats`: from the entitlement.
        pub seats: u32 => ["seats" NotATime Count],
        /// ADDITION (D-3): how long deleted files are kept (a span of days).
        pub retention: Span => ["retention" NotATime Count],
        /// ADDITION (D-3): the regions the entitlement allows.
        pub regions_allowed: RegionSet => ["regions_allowed" NotATime Word],
        /// ADDITION (D-3): the entitlement's features.
        pub features: Features => ["features" NotATime Word],
        /// ADDITION (D-3): the sequence of the last operator row applied (a replayed row is stale).
        pub operator_seq: u64 => ["operator_seq" NotATime Count],
        /// ADDITION (D-3): the day a time-driven step of the account's life is due; `None`: none
        /// (set by the apply that wrote the row; `accounts_step_due` lists the accounts due).
        pub step_due: Option<DayStart> => ["step_due" DayStart Time],
        /// `policy`: the account policy (5.10).
        pub policy: AccountPolicy => ["policy" NotATime Policy],
        /// `policy_epoch`: a new epoch invalidates credentials.
        pub policy_epoch: PolicyEpoch => ["policy_epoch" NotATime Count],
        /// `genesis_hash`: hash of the log's first entry: the account's pin.
        pub genesis_hash: Option<Hash48> => ["genesis_hash" NotATime Hash],
        /// `audit_pub`: the team's audit public key, which its audit events are sealed to.
        pub audit_pub: Option<SealPublic> => ["audit_pub" NotATime Key],
        /// `escrow_pub`: the team's escrow public key, which escrowed keys are sealed to.
        pub escrow_pub: Option<SealPublic> => ["escrow_pub" NotATime Key],
        /// `min_client`: a workspace minimum app version on top of the global one.
        pub min_client: Option<ClientVersion> => ["min_client" NotATime Word],
    }

    /// A row of `reg_member` (planning/architecture.md section 5.3): a person or an app in an
    /// account.
    ///
    /// Caller: `RegistryRead::member`, `Change::PutMember`; S9b, S9c, S9g.
    table "reg_member", pub struct MemberRow {
        /// `account_id`.
        pub account: AccountId => ["account_id" NotATime Id],
        /// `member_id` (pseudonymous).
        pub member: MemberId => ["member_id" NotATime Id],
        /// `kind`: person or app.
        pub kind: MemberKind => ["kind" NotATime Word],
        /// `role`: owner, admin, group_admin, helpdesk, member, guest.
        pub role: AccountRole => ["role" NotATime Word],
        /// `admin_scope`: the group subtree a group admin or helpdesk acts in.
        pub admin_scope: Option<UserGroupId> => ["admin_scope" NotATime Id],
        /// `managed`: escrow-recoverable.
        pub managed: bool => ["managed" NotATime Flag],
        /// `state`: pending, invited, active, suspended, removed.
        pub state: MemberState => ["state" NotATime Word],
        /// `key_suite`, `kem_pub`, `sig_pub`: what is sealed to the member goes to `kem_pub` (P-384
        /// and ML-KEM-1024), what the member signs is checked with `sig_pub` (Ed25519 and ML-DSA-87),
        /// and `key_suite` is the number of the suite both bundles are of. `None`: somebody who was
        /// invited and has not come yet. His keys come with his first device.
        pub keys: Option<StrongColumns> => [
            "key_suite" NotATime Word,
            "kem_pub" NotATime Key,
            "sig_pub" NotATime Key
        ],
        /// `key_epoch`: the number of these keys. A `member_rekey` puts the next ones here.
        pub key_epoch: azlin_keys::Epoch => ["key_epoch" NotATime Count],
        /// `quota_cap`: the most this member may use; `None`: no cap.
        pub quota_cap: Option<ByteCount> => ["quota_cap" NotATime Count],
        /// `log_seq`: the team-log position of the member's last entry.
        pub log_seq: u64 => ["log_seq" NotATime Count],
        /// `added_at`: the day the member was added.
        pub added_at: DayStart => ["added_at" DayStart Time],
        /// `removed_at`: the day the member was removed.
        pub removed_at: Option<DayStart> => ["removed_at" DayStart Time],
        /// For `kind = app`: `apps`, `expires_at`, `attestation_policy`.
        pub app: Option<AppFacts> => [
            "apps" NotATime Word,
            "expires_at" DayStart Time,
            "attestation_policy" NotATime Word
        ],
    }

    /// A row of `reg_device` (planning/architecture.md section 5.3): one device of a member.
    ///
    /// Caller: `RegistryRead::device`, `Change::PutDevice`; S9b, S9c, S9g.
    table "reg_device", pub struct DeviceRow {
        /// `device_id`.
        pub device: DeviceId => ["device_id" NotATime Id],
        /// `account_id`.
        pub account: AccountId => ["account_id" NotATime Id],
        /// `member_id`.
        pub member: MemberId => ["member_id" NotATime Id],
        /// `key_suite`, `kem_pub`, `sig_pub`: the device's two bundles and their suite, as in
        /// [`MemberRow`].
        pub keys: StrongColumns => [
            "key_suite" NotATime Word,
            "kem_pub" NotATime Key,
            "sig_pub" NotATime Key
        ],
        /// `hardware_key`: the public key of a second key that lives in the device's security chip,
        /// with its kind and the chip. A device that has one signs every proof twice: with its
        /// bundle and with the chip. `None`: the device named none when it was enrolled.
        pub hardware: Option<HardwareKey> => ["hardware_key" NotATime Key],
        /// `state`: pending (in its hold), active, revoked.
        pub state: DeviceState => ["state" NotATime Word],
        /// `enrolled_by`: own device, quorum, recovery code.
        pub enrolled_by: EnrolledBy => ["enrolled_by" NotATime Word],
        /// `hold_until`: EXACT: the enrollment hold. The one time column section 5.3 says is exact.
        pub hold_until: Option<LeaderTime> => ["hold_until" Exact Time],
        /// `evidence`: device evidence kind.
        pub evidence: Option<DeviceEvidence> => ["evidence" NotATime Word],
        /// `label_sealed`: the device name, sealed to the member.
        pub label_sealed: Option<SealedBlob> => ["label_sealed" NotATime Sealed],
        /// `push_sealed`: the push token, sealed to the push relay's key.
        pub push_sealed: Option<SealedBlob> => ["push_sealed" NotATime Sealed],
        /// `p2p_id`: the iroh id for LAN sync and calls.
        pub p2p_id: Option<[u8; 32]> => ["p2p_id" NotATime Key],
        /// `wipe_requested_at`: the day a wipe was requested.
        pub wipe_requested_at: Option<DayStart> => ["wipe_requested_at" DayStart Time],
        /// `last_seen`: day start.
        pub last_seen: DayStart => ["last_seen" DayStart Time],
        /// `last_named`, `last_attempt`, `last_gave`, `last_restores`, `last_lost`, `last_lost_on`: the last
        /// refresh of the device. See [`LastGiven`]. `None`: it has not asked for a credential yet.
        pub last_given: Option<LastGiven> => [
            "last_named" NotATime Id,
            "last_attempt" NotATime Count,
            "last_gave" NotATime Id,
            "last_restores" NotATime Count,
            "last_lost" NotATime Id,
            "last_lost_on" DayStart Time
        ],
        /// `twice_on`: the last day on which two computers seemed to ask with the key of this device. The
        /// person sees it in the list of the devices, and nothing is locked. `None`: never.
        pub twice_on: Option<DayStart> => ["twice_on" DayStart Time],
        /// ADDITION (D-3): the team-log position of the `device_add` entry (`VerifyAt::ChainSeq`).
        pub added_seq: u64 => ["added_seq" NotATime Count],
        /// ADDITION (D-3): the team-log position of the `device_remove` entry.
        pub removed_seq: Option<u64> => ["removed_seq" NotATime Count],
    }

    /// A row of `reg_revocation` (planning/architecture.md section 5.3): a revoked device, member or key epoch.
    ///
    /// Caller: `RegistryRead::revocation`, `Change::PutRevocation`; S9c, S9f, S9g.
    table "reg_revocation", pub struct RevocationRow {
        /// `subject`: device, member or key epoch.
        pub subject: RevocationSubject => ["subject" NotATime Id],
        /// `at`: the day it was revoked.
        pub at: DayStart => ["at" DayStart Time],
        /// `reason`.
        pub reason: RevokeReason => ["reason" NotATime Word],
        /// ADDITION (D-3): the day from which the row may be pruned (a revoked key is forgotten once the last credential that it
        /// signed has expired); `None`: kept.
        pub prune_after: Option<DayStart> => ["prune_after" DayStart Time],
    }

    /// A row of `reg_invitation` (DRIFT D-3): a paid plan that waits for the first who shows its secret.
    ///
    /// *Example:* somebody orders a team, and the payments service signs a paper with the hash of a secret in
    /// it. The first entry of the new team log brings the secret, and the account gets its plan in the same
    /// step.
    ///
    /// The paper says what the plan is and until when it can be used. No column repeats a part of it.
    ///
    /// Caller: `RegistryRead::invitation`, `Change::PutInvitation`; the order of the first entry.
    table "reg_invitation", pub struct InvitationRow {
        /// `secret_hash`: the hash of the secret. Who knows only the hash opens nothing. So the order of the
        /// first entry brings the secret itself, and every server sees that somebody knew it. It stands in
        /// the log from then on, where it is worth nothing any more: the invitation is used.
        pub secret_hash: Hash48 => ["secret_hash" NotATime Hash],
        /// `signed`: the paper of the payments service. Whoever uses the row checks its signature again, so
        /// one that was signed with a key that was revoked since then gives no plan.
        pub signed: SignedBytes => ["signed" NotATime Signed],
        /// `used_by`: the account that has got the plan. `None`: nobody has shown the secret yet.
        ///
        /// A used row stays until its last day, so a second try with the same secret hears that it was used.
        pub used_by: Option<AccountId> => ["used_by" NotATime Id],
        /// `over_from`: the first day on which the paper is too old for everybody. The row goes away then.
        pub over_from: DayStart => ["over_from" DayStart Time],
    }

    /// A line of an account's log (planning/architecture.md section 4.1: "Moved out of databases
    /// into the registry ... the lockdown log"; DRIFT D-3). Bounded per account.
    ///
    /// Caller: `Change::AppendLog`, `RegistryRead::log_page`; S9b, S9c, S9d, S9f.
    table "reg_account_log", pub struct LogLine {
        /// `account_id`.
        pub account: AccountId => ["account_id" NotATime Id],
        /// `at`: the day.
        pub at: DayStart => ["at" DayStart Time],
        /// `action`: what happened.
        pub action: LogAction => ["action" NotATime Word],
        /// `by`: who authorized it.
        pub by: Option<LogActor> => ["by" NotATime Id],
        /// `detail`: a word of the writing unit's closed list.
        pub detail: SmallText => ["detail" NotATime Word],
    }

    /// A row of `reg_key_epoch` (DRIFT D-3): one key of a metadata group, sealed to the voters.
    /// The behaviour is S9f's; the row is this lane's.
    ///
    /// Caller: `RegistryRead::key_epochs`, `Change::PutKeyEpoch`; S9f, S9g.
    table "reg_key_epoch", pub struct KeyEpochRow {
        /// `meta_group`.
        pub group: MetaGroupId => ["meta_group" NotATime Id],
        /// `kind`: identity or credential.
        pub kind: KeyKind => ["kind" NotATime Word],
        /// `epoch`.
        pub epoch: KeyEpoch => ["epoch" NotATime Count],
        /// `public`: the public key, a bundle of a classical and a post-quantum key.
        pub public: SignerPublic => ["public" NotATime Key],
        /// `cert`: the identity key's certificate of a credential key (azlin-creds' bytes).
        pub cert: Option<SignedBytes> => ["cert" NotATime Signed],
        /// `not_before`: EXACT, the first second of the key's window (a leader stamp).
        pub not_before: LeaderTime => ["not_before" Exact Time],
        /// `not_after`: EXACT, the first second after the window.
        pub not_after: LeaderTime => ["not_after" Exact Time],
        /// `state`: staged, probed, active, previous, retired, revoked.
        pub state: KeyState => ["state" NotATime Word],
        /// `failure`: why the key could not be used.
        pub failure: Option<KeyFailure> => ["failure" NotATime Word],
        /// `sealed`: the secret key sealed to each voter, never opened by the registry.
        pub sealed: Vec<(VoterId, SealedBlob)> => ["sealed" NotATime Sealed],
    }

    /// A row of `reg_group` (planning/architecture.md section 5.3): a user group. The team-log
    /// glue writes it through `groups::group_changes`; the store has a seam for it (`Change::PutGroup`,
    /// `RegistryRead::group`, `groups_page`).
    ///
    /// Caller: `groups::group_changes`, the digest and the dump, the schema list.
    table "reg_group", pub struct GroupRow {
        /// `account_id`: the account the group belongs to.
        pub account: AccountId => ["account_id" NotATime Id],
        /// `group_id`.
        pub group: UserGroupId => ["group_id" NotATime Id],
        /// `parent`: the group this one is nested in.
        pub parent: Option<UserGroupId> => ["parent" NotATime Id],
        /// `kind`: team, department, project or everyone.
        pub kind: GroupKind => ["kind" NotATime Word],
        /// `state`: active or archived.
        pub state: GroupState => ["state" NotATime Word],
        /// `ends_at`: the first day on which the project is over; `None`: no end.
        ///
        /// It is there to be shown, and answers nothing about access. The team log ends the project at a
        /// second, this day begins up to a day later. It also says nothing about the owner of the
        /// project, who keeps his access after the end. Whether somebody is in a group is asked of the
        /// state of the team log, at the leader's time.
        pub ends_at: Option<DayStart> => ["ends_at" DayStart Time],
        /// `name_sealed`: the group's name, sealed; `None` when the `group_create` entry gave none.
        pub name_sealed: Option<SealedBlob> => ["name_sealed" NotATime Sealed],
        /// `key_epoch`: the group key's epoch.
        pub key_epoch: azlin_keys::Epoch => ["key_epoch" NotATime Count],
        /// `key_pub`: the public key of the group with this number, to which the key of a space is wrapped
        /// for everybody in the group. `None`: nobody has made a key for the group yet.
        pub key: Option<SealPublic> => ["key_pub" NotATime Key],
        /// `log_seq`: the team-log position of the group's last entry.
        pub log_seq: u64 => ["log_seq" NotATime Count],
    }

    /// A row of `reg_group_member` (planning/architecture.md section 5.3): one person or app that
    /// a `group_member` entry put into one group. Membership in the groups above is computed.
    ///
    /// Caller: `groups::group_changes`, the digest and the dump, the schema list.
    table "reg_group_member", pub struct GroupMemberRow {
        /// `account_id`.
        pub account: AccountId => ["account_id" NotATime Id],
        /// `group_id`.
        pub group: UserGroupId => ["group_id" NotATime Id],
        /// `member_id`.
        pub member: MemberId => ["member_id" NotATime Id],
        /// `role`: the role in this group.
        pub role: GroupRole => ["role" NotATime Word],
        /// `added_by`: the member who signed the entry.
        pub added_by: MemberId => ["added_by" NotATime Id],
        /// `added_at`: the day the member was put into the group.
        pub added_at: DayStart => ["added_at" DayStart Time],
        /// `expires_at`: the first day on which the membership is over; `None`: no end.
        ///
        /// It answers nothing about access, like [`GroupRow::ends_at`]: it is rounded up to the start of
        /// a day, and it does not know that the project of the membership may end earlier.
        pub expires_at: Option<DayStart> => ["expires_at" DayStart Time],
        /// `log_seq`: the team-log position of the entry.
        pub log_seq: u64 => ["log_seq" NotATime Count],
    }

    /// A row of `reg_group_policy` (planning/architecture.md section 5.3): what one group makes
    /// stricter. The registry stores the patch and never reads it.
    ///
    /// Caller: `groups::group_changes`, the digest and the dump, the schema list.
    table "reg_group_policy", pub struct GroupPolicyRow {
        /// `account_id`.
        pub account: AccountId => ["account_id" NotATime Id],
        /// `group_id`.
        pub group: UserGroupId => ["group_id" NotATime Id],
        /// `patch`: the canonical bytes of a policy patch.
        pub patch: PolicyRest => ["patch" NotATime Policy],
        /// `log_seq`: the team-log position of the entry.
        pub log_seq: u64 => ["log_seq" NotATime Count],
    }
}

/// A proof with a key, and the connection on which it came.
///
/// The one who proves signs over the connection, and the server that has the other end of it writes down
/// which one it was. So a proof that somebody took from one connection proves nothing on another one.
///
/// Caller: the commands of `session`; the server that holds the connection fills in both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProofOnConnection {
    /// What the two ends of the connection have in common, as the server computed it itself. It never
    /// comes from the message.
    pub exporter: Exporter,
    /// The signatures.
    pub proof: KeyProof,
}

/// Whether `shown` is a signature with the keys of a row, for what `from` says in this account, over its
/// connection. A row whose suite has been withdrawn has no key that counts any more: every proof under it
/// is refused.
fn check_row_proof(
    from: &AsksFrom,
    account: &AccountId,
    keys: &StrongColumns,
    hardware: Option<&HardwareKey>,
    shown: &ProofOnConnection,
) -> Result<(), ProofError> {
    let Ok(public) = keys.signer() else {
        return Err(ProofError::Bad);
    };
    let keys = ProofKeys {
        public: &public,
        hardware,
    };
    verify_key_proof(from, account, &shown.exporter, &keys, &shown.proof)
}

impl DeviceRow {
    /// Whether this device has asked for a new credential on this connection, named `last` as the one that it
    /// got last, and counted this question as number `attempt`: its signature set says so, and the signature
    /// of its hardware key when the row names one. The account and the device id in the signed message
    /// are the row's own, so a proof is never checked for one device with the keys of another.
    ///
    /// Implements planning/architecture.md section 2.4 ("refresh").
    ///
    /// Caller: `session` (the refresh of a device).
    pub fn check_question(
        &self,
        last: Option<CredentialNonce>,
        attempt: u32,
        shown: &ProofOnConnection,
    ) -> Result<(), ProofError> {
        let from = AsksFrom::Device {
            device: self.device,
            last,
            attempt,
        };
        let hardware = self.hardware.as_ref();
        check_row_proof(&from, &self.account, &self.keys, hardware, shown)
    }

    /// Whether the answer with this credential was lost on its way to the device. Then nobody may use it.
    /// Whoever does has it from somewhere else, or is the device itself, which gets a new one with its key.
    ///
    /// Caller: the server, on each request with a credential. It answers that the credential has expired.
    #[must_use]
    pub fn is_lost(&self, credential: &CredentialNonce) -> bool {
        self.last_given
            .iter()
            .flat_map(|given| &given.lost)
            .any(|lost| lost.credential == *credential)
    }
}

impl MemberRow {
    /// Whether this app has asked for a new credential on this connection, over the row's own account and
    /// member id. A member has no hardware key: a proof that carries a signature of one is refused.
    ///
    /// A row without keys (somebody who was invited and has not come yet) proves nothing.
    ///
    /// Implements planning/architecture.md section 5.3 ("App principals ... authenticate with a
    /// non-rotating, scoped, expiring key pair").
    ///
    /// Caller: `session` (the refresh of an app principal).
    pub fn check_question(&self, shown: &ProofOnConnection) -> Result<(), ProofError> {
        let Some(keys) = &self.keys else {
            return Err(ProofError::Bad);
        };
        let from = AsksFrom::App(self.member);
        check_row_proof(&from, &self.account, keys, None, shown)
    }
}
