//! The state the team log produces: `TeamState` (planning/architecture.md section 5.9 "The team log
//! and the space chains": "the metadata group applies each entry once, as it arrives, into the
//! registry's tables"; section 5.3 the rows; build unit S17, lane W1-S17c1).
//!
//! `TeamState` holds, for one account, everything the permission check reads and everything `apply`
//! changes: the account, the genesis hash that is the account's pin (planning/
//! architecture.md section 8.4), the members, the devices, the groups and their members, the account
//! policy and the patch of every group, the policy epoch, the delegations, the escrow and audit public
//! keys and the escrow holders, the seal key's epoch, the latest entitlement, the escrow openings that
//! wait, and the head of the chain (an `azlin_chain::Tip`). It holds no clock, no entropy and no I/O.
//!
//! EVERY collection is ordered (`BTreeMap`, `BTreeSet`): two replicas that apply the same entries
//! hold equal states and equal [`TeamState::state_hash`]es, whatever order a member or a device was
//! first inserted in, and nothing in the crate iterates an unordered collection.
//!
//! The state is changed only by `apply::apply` (every field is `pub(crate)`) and, for the restore epoch
//! of its chain, by [`TeamState::raise_floor`] (a verified restore record, nothing else); readers get the
//! accessors below and [`TeamState::view`], plain data for the differential test of lane S47a.
//!
//! LIMITS (planning/architecture.md section 1.4 rule 4: everything has a limit, stated up front; the
//! plan gives no number for the log, so each is an estimate): see the `MAX_*` constants.

use std::collections::{BTreeMap, BTreeSet};

use azlin_chain::{list_times, ChainId, Head, RestoreRefusal, Tip, VerifiedRestore};
use azlin_policy::{effective, Policy, PolicyPatch};
use azlin_regbase::{Place, SealPublic, SignerId, SignerPublic};
use azlin_seams::{
    AccountId, AccountKind, ByteCount, ChainSeq, DeviceId, Epoch, GroupId, Hash48, KeyId, MemberId,
    PolicyEpoch, RestoreEpoch, Stamp,
};

use crate::apply::Actor;
use crate::carry::{about_the_first, LastDay};
use crate::devices::{Device, DeviceState, EnrolledBy, PublicKeys};
use crate::effects::RegistryDelta;
use crate::groups::{Group, GroupFacts, Groups, MemberFacts};
use crate::members::{InRole, KeyStands, Member, MemberState};
use crate::ops::{EntitlementState, EntitlementVersion, EscrowReason, NextGroupKey, OpName, Which};
use crate::order::{standing_of, who_wins, Wins};
use crate::past::Past;
use crate::roles::Role;
use crate::waiting::Waiting;

/// The most members (of any state) an account may have (est.).
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 5.9 ("a company of 1,000
/// people").
///
/// Caller: `admit.rs` (`member_invite`, `genesis`).
pub const MAX_MEMBERS: usize = 100_000;

/// The most devices (of any state, revoked ones included: ids are never reused) an account may have
/// (est.).
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `admit.rs` (`device_add`, `member_join`).
pub const MAX_DEVICES: usize = 1_000_000;

/// The most groups an account may have (est.).
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 7.2 (a department tree).
///
/// Caller: `admit.rs` (`group_create`).
pub const MAX_GROUPS: usize = 10_000;

/// The deepest group tree: a top-level group has depth 0, so at most `MAX_GROUP_DEPTH + 1` levels
/// (est.). Every walk up the tree is bounded by it.
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 7.2.
///
/// Caller: `groups.rs`, `admit.rs` (`group_create`, `group_move`).
pub const MAX_GROUP_DEPTH: usize = 16;

/// The most groups one member may belong to directly (est.).
///
/// Implements planning/architecture.md section 1.4 rule 4.
///
/// Caller: `admit.rs` (`member_invite`, `group_member`).
pub const MAX_GROUPS_PER_MEMBER: usize = 64;

/// The most delegations an account may hold at once (est.): a handful of services (the identity
/// service, the key agent).
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 7.3 (the identity service's
/// authority).
///
/// Caller: `admit.rs` (`delegate`).
pub const MAX_DELEGATIONS: usize = 64;

/// The most escrow holders (est.).
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 7.6 (escrow with a threshold).
///
/// Caller: `admit.rs` (`escrow_set`).
pub const MAX_ESCROW_HOLDERS: usize = 16;

/// The most escrow openings that may wait at once (est.). Nothing in the log ends a waiting opening
/// in v0 (the objection and the cancellation are not in the table: drift row of lane W1-S17c), so
/// the number bounds the state.
///
/// Implements planning/architecture.md section 1.4 rule 4 and section 7.5 (the escrow wait).
///
/// Caller: `admit.rs` (`escrow_open`).
pub const MAX_PENDING_ESCROW_OPENS: usize = 256;

/// A delegation: a key and the exact ops it may sign (planning/architecture.md section 5.9
/// "`delegate` | admin: names a key and the exact ops it may sign", section 7.3 "its key and the
/// exact ops it may sign").
///
/// Implements planning/architecture.md section 5.9 and section 7.3.
///
/// Caller: `TeamState::delegation`, `RegistryDelta::Delegation`, `delegate.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delegation {
    /// The delegate key, a whole key of suite 3. An entry of the delegate names it by its id.
    pub key: SignerPublic,
    /// The ops the key may sign: never empty (an empty set revokes, and the delegation is gone).
    pub ops: BTreeSet<OpName>,
    /// The leader's stamp from which the delegation is over; `None`: it does not expire.
    pub expires: Option<Stamp>,
    /// The member who signed the `delegate` entry.
    pub granted_by: MemberId,
    /// The leader's stamp of the `delegate` entry.
    pub granted_at: Stamp,
    /// The position of the `delegate` entry.
    pub log_seq: ChainSeq,
}

impl Delegation {
    /// Whether the delegation still holds at the leader's stamp `now`: it holds until `expires`, which
    /// is itself already over (an `expires` equal to `now` is expired).
    ///
    /// Implements planning/architecture.md section 2.4 (time is the leader's stamp) and the
    /// authority table v0 (`delegation_expiry_uses_the_leader_stamp`).
    ///
    /// Caller: `delegate.rs` (`covers`).
    pub fn is_live_at(&self, now: Stamp) -> bool {
        self.expires.is_none_or(|expires| now < expires)
    }
}

/// The latest entitlement the payments service submitted (planning/architecture.md section 5.3
/// `reg_account.entitlement`, `quota_bytes`, `seats`; COMMON-W1R R10).
///
/// Implements planning/architecture.md section 5.3.
///
/// Caller: `TeamState::entitlement`, `RegistryDelta::Entitlement`, `apply.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntitlementFacts {
    /// The version: monotone, the higher wins.
    pub version: EntitlementVersion,
    /// Active or lapsed.
    pub state: EntitlementState,
    /// The quota the plan gives.
    pub quota: ByteCount,
    /// The seats the plan gives.
    pub seats: u32,
    /// The leader's stamp of the entry that recorded it.
    pub applied_at: Stamp,
}

/// A key that somebody refused for a new device. Whoever stands no higher than he does lets it in no more. A
/// refusal by somebody who has no say about the devices of the person says nothing, and it cannot take the
/// place of another one: each member has a row of his own for a key.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `TeamState::refusals_of`, `RegistryDelta::DeviceRefused`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedKey {
    /// The key that would have signed for the new device.
    pub key: SignerId,
    /// The id that the device had asked for.
    pub device: DeviceId,
    /// The member who refused it.
    pub by: MemberId,
    /// The leader's stamp of the `device_refuse` entry.
    pub at: Stamp,
    /// The position of the entry.
    pub log_seq: ChainSeq,
}

/// An escrow opening that waits (planning/architecture.md section 7.5 "Opening someone's data through
/// escrow": "72 h for an active member, during which the person or any other admin can object; no
/// wait for a member already offboarded by a quorum"). The entry says when the wait ends.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `TeamState::pending_escrow_opens`, `RegistryDelta::EscrowOpen`, `apply.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingOpen {
    /// The position of the `escrow_open` entry: the opening's id.
    pub seq: ChainSeq,
    /// The member whose escrow is opened.
    pub member: MemberId,
    /// Why.
    pub reason: EscrowReason,
    /// The leader's stamp of the entry.
    pub requested_at: Stamp,
    /// When the wait ends; `None`: no wait applies (the member was already removed).
    pub ready_at: Option<Stamp>,
    /// The members whose devices signed (the signer and the counted cosigners), in order.
    pub signers: Vec<MemberId>,
}

/// Whether the account is still there.
///
/// Implements planning/architecture.md section 5.17.
///
/// Caller: `TeamState::life`, `admit` (a deleted account takes no entry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    /// It is.
    Open,
    /// Its owners deleted it, and the time to call that off is over.
    Deleted {
        /// The `account_delete` entry.
        by: Place,
        /// From when on.
        at: Stamp,
    },
}

/// The proof that everything of an account may be erased. Only [`TeamState::may_be_erased`] makes one, so a
/// function that erases cannot be called because a payment did not arrive.
///
/// ```compile_fail
/// // Nobody but the check of the log can say that an account may be erased.
/// let mine = azlin_teamlog::MayBeErased { account: todo!(), by: todo!(), at: todo!() };
/// ```
///
/// Implements planning/architecture.md section 5.17.
///
/// Caller: the registry's deletion of an account.
#[derive(Debug, PartialEq, Eq)]
pub struct MayBeErased {
    account: AccountId,
    by: Place,
    at: Stamp,
}

impl MayBeErased {
    /// Which account.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The signed `account_delete` entry.
    pub fn by(&self) -> Place {
        self.by
    }

    /// The end of the 14 days.
    pub fn at(&self) -> Stamp {
        self.at
    }
}

/// The state of one account's team log. See the module documentation.
///
/// Implements planning/architecture.md section 5.9 and section 5.3.
///
/// Caller: `apply::apply`, `admit::admit`, `replay::replay`, `verify::verify_signatures`; the registry
/// glue (TEAMLOG-APPLY) holds one for each account; lane S47a compares two through
/// [`TeamState::view`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamState {
    pub(crate) account: AccountId,
    pub(crate) life: Life,
    pub(crate) genesis_hash: Option<Hash48>,
    pub(crate) tip: Tip,
    pub(crate) members: BTreeMap<MemberId, Member>,
    pub(crate) devices: BTreeMap<DeviceId, Device>,
    pub(crate) groups: Groups,
    pub(crate) policy: Policy,
    pub(crate) group_patches: BTreeMap<GroupId, PolicyPatch>,
    pub(crate) policy_epoch: PolicyEpoch,
    pub(crate) delegations: BTreeMap<SignerId, Delegation>,
    pub(crate) escrow_pub: Option<SealPublic>,
    pub(crate) escrow_holders: BTreeSet<MemberId>,
    pub(crate) audit_pub: Option<SealPublic>,
    pub(crate) names_key: Option<KeyId>,
    pub(crate) entitlement: Option<EntitlementFacts>,
    pub(crate) pending_opens: BTreeMap<ChainSeq, PendingOpen>,
    pub(crate) group_keys: BTreeMap<GroupId, NextGroupKey>,
    pub(crate) refused_keys: BTreeMap<(SignerId, MemberId), RefusedKey>,
    pub(crate) waiting: BTreeMap<ChainSeq, Waiting>,
    /// What happened since yesterday. An order that was signed today and comes behind other entries is held against it.
    pub(crate) last_day: LastDay,
    pub(crate) past: Past,
}

impl TeamState {
    /// The state of an account whose log has no entry yet: no member, no device, no group, and an empty
    /// chain whose first entry must be a `genesis`. That entry brings the policy of the account with it, so
    /// the one here is never asked.
    ///
    /// Implements planning/architecture.md section 5.9 (the first entry is the genesis).
    ///
    /// Caller: the registry glue (TEAMLOG-APPLY: a new account), `replay` (a device that verifies from
    /// the first entry), the tests.
    pub fn empty(account: AccountId) -> TeamState {
        TeamState {
            account,
            life: Life::Open,
            genesis_hash: None,
            tip: Tip::new(ChainId::team_log(account)),
            members: BTreeMap::new(),
            devices: BTreeMap::new(),
            groups: Groups::new(),
            policy: Policy::defaults(AccountKind::Personal),
            group_patches: BTreeMap::new(),
            policy_epoch: PolicyEpoch::new(1),
            delegations: BTreeMap::new(),
            escrow_pub: None,
            escrow_holders: BTreeSet::new(),
            audit_pub: None,
            names_key: None,
            entitlement: None,
            pending_opens: BTreeMap::new(),
            group_keys: BTreeMap::new(),
            refused_keys: BTreeMap::new(),
            waiting: BTreeMap::new(),
            last_day: LastDay::default(),
            past: Past::default(),
        }
    }

    /// The state right after a `genesis` entry with the hash `genesis_hash`, stamped `stamp` by the
    /// leader, in the restore epoch `epoch`: the first owner (`owner`, Active, role owner) with its
    /// first device (`device`, Active), the genesis hash pinned, and the chain standing at position
    /// 0. `apply` of a `genesis` entry and this constructor make the same state.
    ///
    /// Implements planning/architecture.md section 5.9 (`genesis`: the first owner device) and
    /// section 8.4 (`genesis_hash` is the account's pin).
    ///
    /// Caller: the tests and the differential tests (a state to start from); `apply.rs` installs the
    /// same rows through the same function.
    #[allow(clippy::too_many_arguments)]
    pub fn genesis_state(
        account: AccountId,
        policy: &Policy,
        owner: MemberId,
        device: DeviceId,
        member_keys: &PublicKeys,
        device_keys: &PublicKeys,
        names_key: KeyId,
        genesis_hash: Hash48,
        stamp: Stamp,
        epoch: RestoreEpoch,
    ) -> TeamState {
        let mut state = TeamState::empty(account);
        state.policy = policy.clone();
        state.install_genesis(
            owner,
            device,
            member_keys,
            device_keys,
            names_key,
            genesis_hash,
            stamp,
        );
        state.tip = Tip::resume(
            Head {
                chain: ChainId::team_log(account),
                seq: ChainSeq::MIN,
                hash: genesis_hash,
            },
            stamp,
            epoch,
        )
        .with_times(list_times(None, ChainSeq::MIN, &genesis_hash, stamp));
        let members = state.members.values().cloned().map(RegistryDelta::Member);
        let devices = state.devices.values().cloned().map(RegistryDelta::Device);
        let rules = RegistryDelta::AccountPolicy {
            policy: state.policy.clone(),
            epoch: state.policy_epoch,
        };
        let rows: Vec<RegistryDelta> = members.chain(devices).chain([rules]).collect();
        state
            .past
            .note(ChainSeq::MIN, stamp, stamp, &rows, &state.groups);
        let first = Place {
            seq: ChainSeq::MIN,
            hash: genesis_hash,
            restores: epoch,
        };
        let about = about_the_first(&owner, &device);
        state
            .last_day
            .note_entry(first, stamp, genesis_hash, about);
        state
    }

    /// Writes the rows a `genesis` makes: the first owner, its first device, the genesis hash. The
    /// chain is the caller's.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn install_genesis(
        &mut self,
        owner: MemberId,
        device: DeviceId,
        member_keys: &PublicKeys,
        device_keys: &PublicKeys,
        names_key: KeyId,
        genesis_hash: Hash48,
        stamp: Stamp,
    ) {
        self.genesis_hash = Some(genesis_hash);
        self.names_key = Some(names_key);
        self.members.insert(
            owner,
            Member {
                id: owner,
                kind: azlin_seams::MemberKind::Person,
                role: Role::Owner,
                admin_scope: None,
                managed: self.policy.managed_default.is_managed(),
                state: MemberState::Active,
                keys: Some(member_keys.clone()),
                key_epoch: Epoch::FIRST,
                key_seq: ChainSeq::MIN,
                key_stands: KeyStands::InUse,
                in_role: InRole::FromTheStart,
                admin_since: InRole::FromTheStart,
                role_from: ChainSeq::MIN,
                passkeys: BTreeMap::new(),
                passkey_missed_until: None,
                recovery: None,
                invite: None,
                app: None,
                added_at: stamp,
                removed_at: None,
                out_from: None,
                out_at: None,
                away: Vec::new(),
                locked_at: None,
                log_seq: ChainSeq::MIN,
            },
        );
        self.devices.insert(
            device,
            Device {
                id: device,
                member: owner,
                keys: device_keys.clone(),
                state: DeviceState::Active,
                enrolled_by: EnrolledBy::Genesis,
                label: None,
                added_at: stamp,
                revoked_at: None,
                hold: None,
                out_from: None,
                log_seq: ChainSeq::MIN,
            },
        );
    }

    /// Whether the log has no entry yet: the next entry must be a `genesis`.
    ///
    /// Implements planning/architecture.md section 5.9 (the first entry is the genesis).
    ///
    /// Caller: `admit.rs` and `apply.rs` (`genesis` only on an empty state), the tests.
    pub fn is_empty(&self) -> bool {
        self.tip.head().is_none()
    }

    /// The account.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// Whether the account is still there.
    pub fn life(&self) -> Life {
        self.life
    }

    /// The proof that everything of this account may be erased now; `None` while it is open, and while the
    /// deletion can still be called off.
    ///
    /// Implements planning/architecture.md section 5.17.
    ///
    /// Caller: the registry's deletion of an account, after it has settled the state to the signed time
    /// ([`crate::settle`]).
    pub fn may_be_erased(&self) -> Option<MayBeErased> {
        match self.life {
            Life::Open => None,
            Life::Deleted { by, at } => Some(MayBeErased {
                account: self.account,
                by,
                at,
            }),
        }
    }

    /// The hash of the genesis entry: the account's pin; `None` before the genesis.
    ///
    /// Implements planning/architecture.md section 5.3 (`reg_account.genesis_hash`).
    ///
    /// Caller: the registry glue (`reg_account.genesis_hash`), the tests.
    pub fn genesis_hash(&self) -> Option<Hash48> {
        self.genesis_hash
    }

    /// The link state of the chain: the head, the stamp of the newest entry and the restore epoch.
    ///
    /// Implements planning/architecture.md section 5.9 (hash-chained).
    ///
    /// Caller: the registry glue (a checkpoint), `admit.rs` (the chain check).
    pub fn tip(&self) -> &Tip {
        &self.tip
    }

    /// Raises the restore epoch this chain stands in to the epoch of a VERIFIED restore record: the one
    /// way the epoch moves (X-DELTA-W1S47A-3, decision D-W1S17C3). `admit` refuses every entry whose
    /// epoch is not exactly the floor, so no entry of any device can raise it, and the entries of the
    /// lost timeline of a restore (an older epoch) and of an unannounced one (a newer epoch) are refused
    /// as alarms. A record whose epoch is not above the floor has been applied already: `Replayed`, the
    /// state as it was.
    ///
    /// The witness is `azlin_chain::VerifiedRestore`, which only `verify_record` (or `reanchor`) makes:
    /// this method takes no bare epoch, so nothing but a record that passed the restore trust (the map
    /// key's signature, planning/architecture.md section 12 E4) can call it with an epoch. Rebuilding
    /// the state at the position the record lists for this account is the glue's (CHAIN-GLUE): an entry
    /// that does not chain from the survivor is refused as a gap or a fork.
    ///
    /// Implements planning/architecture.md section 5.13 ("The only way back is an announced restore")
    /// and section 6.10 V3 (the operator signs the restore epoch with the map key).
    ///
    /// Caller: the registry glue's restore handler (CHAIN-GLUE, TEAMLOG-APPLY): it calls
    /// `azlin_chain::reanchor`, then this for the team log of every account of the group; for a NEW
    /// account after a restore it verifies the group's last restore record again and calls this on the
    /// empty state before the genesis; the tests.
    ///
    /// ```compile_fail
    /// // A bare epoch cannot raise the floor: only the witness of a verified restore can.
    /// use azlin_seams::{AccountId, RestoreEpoch};
    /// let mut state = azlin_teamlog::TeamState::empty(AccountId::from_bytes([1; 16]));
    /// let _ = state.raise_floor(RestoreEpoch::new(9));
    /// ```
    pub fn raise_floor(&mut self, restore: &VerifiedRestore) -> Result<(), RestoreRefusal> {
        let floor = self.tip.epoch();
        if restore.epoch() <= floor {
            return Err(RestoreRefusal::Replayed {
                record: restore.epoch(),
                pinned: floor,
            });
        }
        self.tip.raise_floor(restore.epoch());
        Ok(())
    }

    /// The head of the chain: the position and hash of the newest entry; `None` before the genesis.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the registry glue and the tests (`replay_from_checkpoint_state_equals_from_genesis`).
    pub fn head(&self) -> Option<Head> {
        self.tip.head()
    }

    /// The member with this id.
    pub fn member(&self, id: &MemberId) -> Option<&Member> {
        self.members.get(id)
    }

    /// Every member, in the order of the ids.
    pub fn members(&self) -> impl Iterator<Item = &Member> {
        self.members.values()
    }

    /// The device with this id (any state).
    pub fn device(&self, id: &DeviceId) -> Option<&Device> {
        self.devices.get(id)
    }

    /// Every device, in the order of the ids.
    pub fn devices(&self) -> impl Iterator<Item = &Device> {
        self.devices.values()
    }

    /// The devices of a member (any state), in the order of the ids.
    pub fn devices_of<'a>(&'a self, member: &'a MemberId) -> impl Iterator<Item = &'a Device> + 'a {
        self.devices
            .values()
            .filter(move |device| device.member == *member)
    }

    /// The devices that a `device_remove` by this signer takes out: those that are not out already. A device
    /// that still waits goes only when the signer stands higher than those who bring it in.
    ///
    /// Example: Anna's paper brings in a new laptop, and a thief has her phone. "Everything but this phone"
    /// takes her old laptop out and leaves the new one waiting.
    ///
    /// Implements planning/architecture.md section 5.9 (`device_remove`) and section 7.5.
    ///
    /// Caller: `apply`, `admit`, `past.rs` (a loss for each of them), a program that shows what will go.
    pub fn devices_hit_by(&self, which: &Which, by: &Actor, now: Stamp) -> Vec<DeviceId> {
        let is_hit = |device: &&Device| match device.state {
            DeviceState::Revoked => false,
            DeviceState::Active => true,
            DeviceState::Pending { hold_until } if hold_until <= now => true,
            DeviceState::Pending { .. } => {
                let brought_in = device.enrolled_by.standing();
                let signer = standing_of(by, &device.member);
                signer.is_some_and(|signer| who_wins(signer, brought_in) == Wins::First)
            }
        };
        let of_member = |member: &MemberId, but: Option<&DeviceId>| {
            self.devices_of(member)
                .filter(|device| Some(&device.id) != but)
                .filter(is_hit)
                .map(|device| device.id)
                .collect::<Vec<DeviceId>>()
        };
        match which {
            Which::One { device } => self
                .device(device)
                .filter(is_hit)
                .map(|device| device.id)
                .into_iter()
                .collect(),
            Which::AllBut { member, device } => of_member(member, Some(device)),
            Which::All { member } => of_member(member, None),
        }
    }

    /// The groups and their members.
    pub fn groups(&self) -> &Groups {
        &self.groups
    }

    /// The account's policy.
    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// The patch a group set on top of what it inherits; `None` when it set none.
    pub fn group_patch(&self, group: &GroupId) -> Option<&PolicyPatch> {
        self.group_patches.get(group)
    }

    /// The policy that holds for a group: the account's policy with the patches of the groups from the
    /// top of the tree down to this one, each clamped to the level above (`azlin_policy::effective`);
    /// `None` for an unknown group.
    ///
    /// Implements planning/architecture.md section 5.10 ("groups inherit and may only tighten") and
    /// section 7.2.
    ///
    /// Caller: `admit.rs` and `apply.rs` (`policy_set` of a group), the registry glue (`AccountView`
    /// of the links, requests and spaces lanes).
    pub fn effective_policy_of(&self, group: &GroupId) -> Option<Policy> {
        let path = self.groups.path_from_top(group)?;
        let patches: Vec<&PolicyPatch> = path
            .iter()
            .filter_map(|id| self.group_patches.get(id))
            .collect();
        Some(effective(&self.policy, &patches))
    }

    /// The policy a group inherits: the account's policy with the patches of the groups ABOVE it (not
    /// its own), each clamped to the level above; `None` for an unknown group. A group's own patch must
    /// tighten this (`azlin_policy::check_tightens`).
    ///
    /// Implements planning/architecture.md section 5.10 ("groups inherit and may only tighten").
    ///
    /// Caller: `admit.rs` (`policy_set` of a group).
    pub(crate) fn inherited_policy_of(&self, group: &GroupId) -> Option<Policy> {
        let path = self.groups.path_from_top(group)?;
        let patches: Vec<&PolicyPatch> = path
            .iter()
            .filter(|id| *id != group)
            .filter_map(|id| self.group_patches.get(id))
            .collect();
        Some(effective(&self.policy, &patches))
    }

    /// The policy that would hold for a group if its own patch were `patch` (an empty patch removes
    /// the group's patch): the effective policy after a `policy_set` of the group, before it is made.
    /// `None` for an unknown group.
    ///
    /// Implements planning/architecture.md section 5.10 and section 7.2 (the policy epoch moves when
    /// the effective policy of the subject changes).
    ///
    /// Caller: `admit.rs` and `apply.rs` (`policy_set` of a group): the one place the new effective
    /// policy of a group is computed.
    pub(crate) fn effective_with_patch(
        &self,
        group: &GroupId,
        patch: &PolicyPatch,
    ) -> Option<Policy> {
        let path = self.groups.path_from_top(group)?;
        let patches: Vec<&PolicyPatch> = path
            .iter()
            .filter_map(|id| {
                if id == group {
                    if patch.is_empty() {
                        None
                    } else {
                        Some(patch)
                    }
                } else {
                    self.group_patches.get(id)
                }
            })
            .collect();
        Some(effective(&self.policy, &patches))
    }

    /// The policy epoch: a policy change bumps it and an older credential is refused.
    ///
    /// Implements planning/architecture.md section 5.11 (`policy_epoch`).
    ///
    /// Caller: the registry glue (`reg_account.policy_epoch`).
    pub fn policy_epoch(&self) -> PolicyEpoch {
        self.policy_epoch
    }

    /// The delegation of a key.
    pub fn delegation(&self, key: &SignerId) -> Option<&Delegation> {
        self.delegations.get(key)
    }

    /// Every delegation, in the order of the keys.
    pub fn delegations(&self) -> impl Iterator<Item = &Delegation> {
        self.delegations.values()
    }

    /// The escrow public key; `None` until an `escrow_set`.
    pub fn escrow_pub(&self) -> Option<&SealPublic> {
        self.escrow_pub.as_ref()
    }

    /// The escrow holders.
    pub fn escrow_holders(&self) -> &BTreeSet<MemberId> {
        &self.escrow_holders
    }

    /// The audit public key; `None` until an `audit_key_set`.
    pub fn audit_pub(&self) -> Option<&SealPublic> {
        self.audit_pub.as_ref()
    }

    /// The id of the key with which the names in this log are sealed. The first entry says it, and it never changes.
    /// `None` before the first entry.
    ///
    /// Example: the envelope that Bob gets has a key inside with another id. Then somebody sealed him a false one,
    /// and his device asks for the next.
    ///
    /// Implements planning/architecture.md section 5.9 (`sealed`).
    ///
    /// Caller: the node (which wraps it takes), every device that opens the key of the names.
    pub fn names_key(&self) -> Option<KeyId> {
        self.names_key
    }

    /// The latest entitlement; `None` until the payments service submitted one.
    pub fn entitlement(&self) -> Option<&EntitlementFacts> {
        self.entitlement.as_ref()
    }

    /// The escrow openings that wait, in the order of their positions.
    pub fn pending_escrow_opens(&self) -> impl Iterator<Item = &PendingOpen> {
        self.pending_opens.values()
    }

    /// The newest key of a group with its number; `None` for a group that has the key it was made with.
    ///
    /// Implements planning/architecture.md section 5.9.
    ///
    /// Caller: the registry glue, the wraps of a group key.
    pub fn group_key(&self, group: &GroupId) -> Option<&NextGroupKey> {
        self.group_keys.get(group)
    }

    /// Everybody who refused this key for a new device.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: `admit` (`device_add`), the program that shows a request for a new device.
    pub fn refusals_of<'a>(&'a self, key: &SignerId) -> impl Iterator<Item = &'a RefusedKey> + 'a {
        let least = (*key, MemberId::from_bytes([0; 16]));
        let most = (*key, MemberId::from_bytes([0xFF; 16]));
        self.refused_keys.range(least..=most).map(|(_, row)| row)
    }

    /// Every key that this member refused.
    pub(crate) fn refusals_by<'a>(
        &'a self,
        member: &'a MemberId,
    ) -> impl Iterator<Item = &'a RefusedKey> + 'a {
        self.refused_keys
            .values()
            .filter(move |row| row.by == *member)
    }

    /// The orders that wait, in the order of their positions.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: the registry glue (the notices, the tick that settles them), the apps.
    pub fn waiting(&self) -> impl Iterator<Item = &Waiting> {
        self.waiting.values()
    }

    /// The key that checks the signatures of a device (any state, revoked ones included: a signature of a revoked
    /// device is told apart from a signature of an unknown one); `None` for an unknown device.
    ///
    /// Implements planning/architecture.md section 5.9 ("every entry is signed by a device").
    ///
    /// Caller: `verify.rs` (`verify_signatures`), the registry glue (`DeviceDirectory`).
    pub fn device_key(&self, device: DeviceId) -> Option<&SignerPublic> {
        self.devices.get(&device).map(|found| found.keys.signer())
    }

    /// Whether the device may sign at the leader's stamp `now`: it exists and is Active, or Pending
    /// with its hold over. This says nothing about its member.
    ///
    /// Implements planning/architecture.md section 7.5 (the enrollment hold).
    ///
    /// Caller: `admit.rs` (the signer and the cosigners).
    pub fn device_is_active_at(&self, device: &DeviceId, now: Stamp) -> bool {
        match self.devices.get(device) {
            Some(found) => found.state.is_active_at(now),
            None => false,
        }
    }

    /// How many Active owners there are, not counting `except`.
    ///
    /// Implements planning/architecture.md section 7.2 ("owner: everything, billing, owners") and the
    /// authority table v0 ("at least one Active owner remains").
    ///
    /// Caller: `admit.rs` (`last_owner`).
    pub fn active_owner_count(&self, except: Option<&MemberId>) -> usize {
        self.members
            .values()
            .filter(|member| {
                member.role == Role::Owner
                    && member.state == MemberState::Active
                    && Some(&member.id) != except
            })
            .count()
    }
}

/// A plain copy of a `TeamState` for the differential test of lane S47a: the same rows in the same
/// order, with no behaviour, so that two states (the production one and the reference model's) can be
/// compared field by field. Equal states have equal views.
///
/// Implements planning/architecture.md section 12 E1 ("one pure function, checked against a separate
/// reference model").
///
/// Caller: lane S47a (`project.rs`), the tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateView {
    /// The account.
    pub account: AccountId,
    /// Whether the account is still there.
    pub life: Life,
    /// The genesis hash.
    pub genesis_hash: Option<Hash48>,
    /// The head of the chain.
    pub head: Option<Head>,
    /// The stamp of the newest entry.
    pub last_at: Option<Stamp>,
    /// The restore epoch the next entry must have at least.
    pub restore_epoch: RestoreEpoch,
    /// Every member, in the order of the ids.
    pub members: Vec<Member>,
    /// Every device, in the order of the ids.
    pub devices: Vec<Device>,
    /// Every group, in the order of the ids.
    pub groups: Vec<Group>,
    /// Every (group, member) pair, in order.
    pub group_members: Vec<(GroupId, MemberId)>,
    /// The account's policy.
    pub policy: Policy,
    /// The patch of every group that set one, in the order of the ids.
    pub group_patches: Vec<(GroupId, PolicyPatch)>,
    /// The policy epoch.
    pub policy_epoch: PolicyEpoch,
    /// Every delegation, in the order of the keys.
    pub delegations: Vec<Delegation>,
    /// The escrow public key.
    pub escrow_pub: Option<SealPublic>,
    /// The escrow holders, in order.
    pub escrow_holders: Vec<MemberId>,
    /// The audit public key.
    pub audit_pub: Option<SealPublic>,
    /// The id of the key of the names.
    pub names_key: Option<KeyId>,
    /// The latest entitlement.
    pub entitlement: Option<EntitlementFacts>,
    /// The escrow openings that wait, in the order of their positions.
    pub pending_escrow_opens: Vec<PendingOpen>,
    /// The newest key of every group whose key was changed, in the order of the ids.
    pub group_keys: Vec<(GroupId, NextGroupKey)>,
    /// The keys that were refused for a new device, in the order of the keys.
    pub refused_keys: Vec<RefusedKey>,
    /// The orders that wait, in the order of their positions.
    pub waiting: Vec<Waiting>,
    /// The kind, state and end of every group that a `group_kind` or `group_state` entry changed, in
    /// the order of the ids. A group that is not here is an active department with no end.
    pub group_facts: Vec<(GroupId, GroupFacts)>,
    /// The role and the end of every membership that a `group_role` entry changed, in the order of the
    /// pairs. A membership that is not here is a plain member with no end.
    pub member_facts: Vec<((GroupId, MemberId), MemberFacts)>,
}

impl TeamState {
    /// The plain copy of this state.
    ///
    /// Implements planning/architecture.md section 12 E1 (the differential test compares states).
    ///
    /// Caller: lane S47a (`project.rs`), the tests (`view_is_plain_data_and_equal_for_equal_states`).
    pub fn view(&self) -> StateView {
        StateView {
            account: self.account,
            life: self.life,
            genesis_hash: self.genesis_hash,
            head: self.tip.head(),
            last_at: self.tip.last_at(),
            restore_epoch: self.tip.epoch(),
            members: self.members.values().cloned().collect(),
            devices: self.devices.values().cloned().collect(),
            groups: self.groups.iter().cloned().collect(),
            group_members: self.groups.membership_pairs(),
            policy: self.policy.clone(),
            group_patches: self
                .group_patches
                .iter()
                .map(|(group, patch)| (*group, patch.clone()))
                .collect(),
            policy_epoch: self.policy_epoch,
            delegations: self.delegations.values().cloned().collect(),
            escrow_pub: self.escrow_pub.clone(),
            escrow_holders: self.escrow_holders.iter().copied().collect(),
            audit_pub: self.audit_pub.clone(),
            names_key: self.names_key,
            entitlement: self.entitlement.clone(),
            pending_escrow_opens: self.pending_opens.values().cloned().collect(),
            group_keys: self
                .group_keys
                .iter()
                .map(|(group, key)| (*group, key.clone()))
                .collect(),
            refused_keys: self.refused_keys.values().cloned().collect(),
            waiting: self.waiting.values().cloned().collect(),
            group_facts: self
                .groups
                .facts_iter()
                .map(|(group, facts)| (*group, *facts))
                .collect(),
            member_facts: self
                .groups
                .member_facts_iter()
                .map(|(pair, facts)| (*pair, *facts))
                .collect(),
        }
    }
}
