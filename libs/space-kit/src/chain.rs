//! The chain of a space: signed entries that say who holds which role, and which key each epoch of
//! the space has. The rules are those of azlin-spaces (`admit`, `apply`); this module is the form of
//! an entry on a drive and the facts the rules ask for.
//!
//! `s/<space>/c/<number>.json`. An entry names how many entries the people log had when it was
//! signed. The rules judge the signer as of then, and that number never goes down along a chain.
//!
//! A device that is removed from the account could still sign an entry that names an older people log. It is refused as soon as
//! the chain has an entry from after the removal. Removing a member writes one into every chain it
//! had a role in. Removing a device, or a lockdown, writes one (the new key) into every space the
//! remover manages, and into the others when one of their managers looks next. Until then a removed
//! device of a manager that can write to the drive could add an entry there.

use std::collections::BTreeMap;

use azlin_keys::DirectoryError;
use azlin_policy::Policy;
use azlin_seams::{
    signing_input, AccountId, AccountKind, AccountRole, ChainSeq, DeviceDirectory, DeviceId, Epoch, GroupId, Hash32,
    KeyId, MemberId, MemberKind, MixedVerifier, RestoreEpoch, SpaceId, UnixTime, VerifyAt, VerifyKey,
};
use azlin_spaces::{
    admit, apply, entry_hash, verify_entry, AccountView, Grantee, HistoryMode, Payer, RekeyReason, SignerFacts,
    SpaceEntry, SpaceKind, SpaceOp, SpaceRole, SpaceState, SPACE_CHAIN_DOMAIN,
};
use azul_storage::Drive;
use serde::{Deserialize, Serialize};

use crate::{
    keys::{id16, policy, PublicKeys, SecretKeys},
    people::People,
    util::{b64, conflict, corrupt, create, denied, hex, now, read, unb64, unhex, Result, RECORD_LIMIT},
};

/// An op of a chain in its stored form.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ChainOp {
    Create { manager: String, key: String, uploads: String },
    Grant { member: String, role: String },
    Revoke { member: String },
    Rekey { epoch: u32, key: String, uploads: String, why: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    v: u32,
    space: String,
    seq: u64,
    prev: String,
    at: u64,
    by: String,
    people: u64,
    what: ChainOp,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    body: String,
    sig: String,
}

/// One line of the space's audit: what a signed entry did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Done {
    pub(crate) at: u64,
    pub(crate) by: MemberId,
    pub(crate) what: ChainOp,
}

/// A space's chain, checked, and what it says now.
#[derive(Clone, Debug)]
pub(crate) struct Chain {
    pub(crate) space: SpaceId,
    pub(crate) next: u64,
    pub(crate) head: Hash32,
    last_at: u64,
    last_people: u64,
    state: SpaceState,
    /// The public key that uploads are sealed to, per epoch: signed with the epoch's entry.
    uploads: BTreeMap<u32, String>,
    /// How many entries the people log had when the newest key was signed.
    epoch_people: u64,
    pub(crate) done: Vec<Done>,
}

/// The account as of an entry.
struct View<'a> {
    people: &'a People,
    len: u64,
    policy: Policy,
}

impl View<'_> {
    fn facts(&self, device: &DeviceId) -> Option<SignerFacts> {
        let d = self.people.devices.get(device)?;
        let m = self.people.members.get(&d.member)?;
        Some(SignerFacts {
            device: *device,
            member: d.member,
            account: self.people.account,
            member_kind: MemberKind::Person,
            device_active: self.people.is_active(device, self.len),
            member_active: self.people.is_member(&d.member, self.len),
            account_role: if m.owner { AccountRole::Owner } else { AccountRole::Member },
        })
    }
}

impl AccountView for View<'_> {
    fn policy(&self) -> &Policy {
        &self.policy
    }
    fn kind(&self) -> AccountKind {
        AccountKind::Team
    }
    fn members_may_create(&self, _kind: SpaceKind) -> bool {
        false
    }
    fn is_member(&self, member: MemberId) -> bool {
        self.people.is_member(&member, self.len)
    }
    fn has_group(&self, _group: GroupId) -> bool {
        false
    }
    fn groups_of(&self, _member: MemberId) -> Vec<GroupId> {
        Vec::new()
    }
    fn same_account(&self, account: AccountId) -> bool {
        account == self.people.account
    }
    fn has_root_space(&self) -> bool {
        false
    }
    fn signer_facts(&self, device: DeviceId) -> Option<SignerFacts> {
        self.facts(&device)
    }
}

/// The devices' signing keys, for `verify_entry`.
struct Directory<'a>(&'a People);

impl Directory<'_> {
    fn bundle(&self, device: &DeviceId) -> std::result::Result<Vec<u8>, DirectoryError> {
        let device = self.0.devices.get(device).ok_or(DirectoryError::Unknown)?;
        device.keys.sign_bundle().map_err(|_| DirectoryError::Unavailable)
    }
}

impl DeviceDirectory for Directory<'_> {
    /// The Ed25519 part of the bundle, its first 32 bytes. Never used alone: `strong_key` always answers a bundle, and an entry of a device
    /// that has one is checked against the whole of it.
    fn verify_key(&self, device: &DeviceId, _at: VerifyAt) -> std::result::Result<VerifyKey, DirectoryError> {
        let bundle = self.bundle(device)?;
        let part = bundle.get(..32).and_then(|b| <[u8; 32]>::try_from(b).ok());
        part.map(VerifyKey::from_bytes).ok_or(DirectoryError::Unavailable)
    }

    fn strong_key(&self, device: &DeviceId, _at: VerifyAt) -> std::result::Result<Option<Vec<u8>>, DirectoryError> {
        self.bundle(device).map(Some)
    }
}

/// A member as a grantee.
pub(crate) fn member(id: MemberId) -> Grantee {
    Grantee::Member(id)
}

fn to_op(key: &str, op: &ChainOp) -> Result<SpaceOp> {
    let member_of = |text: &str| id16(key, text).map(|id| Grantee::Member(MemberId::from_bytes(id)));
    Ok(match op {
        ChainOp::Create { manager, key: commitment, .. } => SpaceOp::Create {
            kind: SpaceKind::Shared,
            history: HistoryMode::Full,
            first_manager: MemberId::from_bytes(id16(key, manager)?),
            key_id: KeyId::from_bytes(unhex::<32>(key, commitment)?),
        },
        ChainOp::Grant { member, role } => SpaceOp::Grant {
            grantee: member_of(member)?,
            role: role.parse().map_err(|_| corrupt(key, format!("\"{role}\" is no role")))?,
            cap_bytes: None,
            payer: Payer::Owner,
        },
        ChainOp::Revoke { member } => SpaceOp::Revoke { grantee: member_of(member)? },
        ChainOp::Rekey { epoch, key: commitment, why, .. } => SpaceOp::Rekey {
            epoch: Epoch::new(*epoch).ok_or_else(|| corrupt(key, "epoch 0"))?,
            key_id: KeyId::from_bytes(unhex::<32>(key, commitment)?),
            reason: why.parse::<RekeyReason>().map_err(|_| corrupt(key, format!("\"{why}\" is no reason")))?,
        },
    })
}

impl Chain {
    fn key_of(space: &SpaceId, seq: u64) -> String {
        format!("s/{}/c/{seq:012}.json", hex(space.as_bytes()))
    }

    fn empty(space: SpaceId, account: AccountId) -> Chain {
        Chain {
            space,
            next: 0,
            head: Hash32::ZERO,
            last_at: 0,
            last_people: 0,
            state: SpaceState::new(space, account),
            uploads: BTreeMap::new(),
            epoch_people: 0,
            done: Vec::new(),
        }
    }

    /// The chain of `space`, read and checked. `None` when the space does not exist.
    pub(crate) fn load(drive: &dyn Drive, people: &mut People, space: SpaceId) -> Result<Option<Chain>> {
        let mut chain = Chain::empty(space, people.account);
        chain.refresh(drive, people)?;
        Ok((chain.next > 0).then_some(chain))
    }

    /// Reads the entries that came since. One request when there are none.
    pub(crate) fn refresh(&mut self, drive: &dyn Drive, people: &mut People) -> Result<bool> {
        let mut grew = false;
        while let Some(bytes) = read(drive, &Chain::key_of(&self.space, self.next), RECORD_LIMIT)? {
            self.take(drive, people, &bytes)?;
            grew = true;
        }
        Ok(grew)
    }

    /// The hash of the entry `seq` as the drive holds it.
    pub(crate) fn hash_at(drive: &dyn Drive, space: &SpaceId, seq: u64) -> Result<Option<Hash32>> {
        let key = Chain::key_of(space, seq);
        let Some(bytes) = read(drive, &key, RECORD_LIMIT)? else { return Ok(None) };
        let entry: Entry = serde_json::from_slice(&bytes).map_err(|e| corrupt(&key, format!("no entry: {e}")))?;
        let raw = unb64(&key, &entry.body)?;
        Ok(Some(entry_hash(&signing_input(&SPACE_CHAIN_DOMAIN, &raw))))
    }

    /// Checks one entry and applies it.
    fn take(&mut self, drive: &dyn Drive, people: &mut People, bytes: &[u8]) -> Result<()> {
        let key = Chain::key_of(&self.space, self.next);
        let entry: Entry = serde_json::from_slice(bytes).map_err(|e| corrupt(&key, format!("no entry: {e}")))?;
        let raw = unb64(&key, &entry.body)?;
        let body: Body = serde_json::from_slice(&raw).map_err(|e| corrupt(&key, format!("no entry: {e}")))?;
        if body.v != 1 || body.space != hex(self.space.as_bytes()) {
            return Err(corrupt(&key, "it is of another space or another version"));
        }
        if body.people > people.next {
            people.refresh(drive)?;
        }
        if body.people > people.next || body.people < self.last_people {
            return Err(corrupt(&key, "it was signed against another state of the account"));
        }
        let preimage = signing_input(&SPACE_CHAIN_DOMAIN, &raw);
        let signed = SpaceEntry {
            space: self.space,
            seq: ChainSeq::new(body.seq),
            prev: Hash32::from_bytes(unhex::<32>(&key, &body.prev)?),
            hash: entry_hash(&preimage),
            epoch: RestoreEpoch::ZERO,
            signer: DeviceId::from_bytes(id16(&key, &body.by)?),
            op: to_op(&key, &body.what)?,
            sig: unb64(&key, &entry.sig)?,
            cosigs: Vec::new(),
            preimage,
        };
        let at = UnixTime::from_secs(body.at);
        let refused = |why: azlin_spaces::SpaceRefusal| denied(why.to_string());
        let proposal = verify_entry(&signed, &Directory(people), &MixedVerifier::new(policy()), at)
            .map_err(|why| corrupt(&key, why.to_string()))?;
        let view = View { people, len: body.people, policy: Policy::defaults(AccountKind::Team) };
        let who = view.facts(&signed.signer).ok_or_else(|| corrupt(&key, "an unknown device signed it"))?;
        let admitted = admit(&self.state, &proposal, &who, &view, at).map_err(refused)?;
        let mut state = self.state.clone();
        if !apply(&mut state, admitted).applied {
            return Err(corrupt(&key, "it does not fit the chain"));
        }
        if let ChainOp::Create { uploads, .. } | ChainOp::Rekey { uploads, .. } = &body.what {
            unb64(&key, uploads)?;
            let epoch = state.key_epoch().map_or(1, Epoch::get);
            self.uploads.insert(epoch, uploads.clone());
            self.epoch_people = body.people;
        }
        self.state = state;
        self.head = signed.hash;
        self.last_at = body.at;
        self.last_people = body.people;
        self.next += 1;
        self.done.push(Done { at: body.at, by: who.member, what: body.what });
        Ok(())
    }

    /// Appends `what`, signed by `keys`. Checked here first with the rules every reader applies.
    /// `make` is called with the chain as it is, again when another device's entry came in between.
    pub(crate) fn append(
        &mut self,
        drive: &dyn Drive,
        people: &mut People,
        keys: &SecretKeys,
        mut make: impl FnMut(&Chain, &People) -> Result<ChainOp>,
    ) -> Result<()> {
        for _ in 0..32 {
            people.refresh(drive)?;
            self.refresh(drive, people)?;
            let body = Body {
                v: 1,
                space: hex(self.space.as_bytes()),
                seq: self.next,
                prev: hex(self.head.as_bytes()),
                at: now().max(self.last_at),
                by: hex(keys.id.as_bytes()),
                people: people.next,
                what: make(self, people)?,
            };
            let raw = serde_json::to_vec(&body).map_err(|e| corrupt("a new entry", e.to_string()))?;
            let sig = keys.sign_preimage(&signing_input(&SPACE_CHAIN_DOMAIN, &raw))?;
            let bytes = serde_json::to_vec(&Entry { body: b64(&raw), sig: b64(&sig) })
                .map_err(|e| corrupt("a new entry", e.to_string()))?;
            let mut after = self.clone();
            after.take(drive, people, &bytes)?;
            if create(drive, &Chain::key_of(&self.space, self.next), &bytes)? {
                *self = after;
                return Ok(());
            }
        }
        Err(conflict("the space (it kept changing)"))
    }

    /// Makes the chain of a new space. `Conflict` when the space is there already, and when the people
    /// changed since the key was sealed to them.
    pub(crate) fn create(
        drive: &dyn Drive,
        people: &mut People,
        space: SpaceId,
        keys: &SecretKeys,
        what: ChainOp,
    ) -> Result<Chain> {
        let sealed_for = people.next;
        let mut chain = Chain::empty(space, people.account);
        chain.append(drive, people, keys, |chain, people| {
            if chain.next == 0 && people.next == sealed_for {
                Ok(what.clone())
            } else {
                Err(conflict("the space (it, or the account, changed just now)"))
            }
        })?;
        Ok(chain)
    }

    pub(crate) fn epoch(&self) -> u32 {
        self.state.key_epoch().map_or(1, Epoch::get)
    }

    /// What the signed entry of the newest epoch says of its key.
    pub(crate) fn commitment(&self) -> Option<[u8; 32]> {
        let epoch = self.state.key_epoch()?;
        self.state.epoch_record(epoch).map(|record| *record.key_id.as_bytes())
    }

    pub(crate) fn epoch_people(&self) -> u64 {
        self.epoch_people
    }

    /// Whether `commitment` is the key a signed entry named for `epoch`.
    pub(crate) fn is_authorized(&self, epoch: u32, commitment: &[u8; 32]) -> bool {
        Epoch::new(epoch).is_some_and(|e| azlin_spaces::epoch_authorized(&self.state, e, &KeyId::from_bytes(*commitment)))
    }

    /// The key uploads are sealed to in the newest epoch, and the epoch.
    pub(crate) fn uploads_key(&self) -> Option<(u32, PublicKeys)> {
        let (epoch, kem) = self.uploads.last_key_value()?;
        Some((*epoch, PublicKeys { sign: String::new(), kem: kem.clone() }))
    }

    pub(crate) fn role(&self, id: &MemberId) -> Option<SpaceRole> {
        self.state.grant(&member(*id)).filter(|g| g.is_active()).map(|g| g.role)
    }

    /// The members with a role in force, in the order of their ids.
    pub(crate) fn roles(&self) -> Vec<(MemberId, SpaceRole)> {
        self.state
            .active_grants()
            .filter_map(|g| match g.grantee {
                Grantee::Member(id) => Some((id, g.role)),
                _ => None,
            })
            .collect()
    }

    /// Whether a member that could read has left and the key is still the old one.
    pub(crate) fn rekey_due(&self) -> Option<RekeyReason> {
        self.state.rekey_due()
    }
}
