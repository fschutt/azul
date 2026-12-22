//! The chain of a space: signed entries that say who holds which role, and which key each epoch of
//! the space has. The rules are those of azlin-spaces (`admit`, `apply`); this module is the form of
//! an entry on a drive and the facts the rules ask for.
//!
//! `s/<space>/c/<number>.json`. The people log names every space with the hash of the first entry of
//! its chain, so nobody brings in a space by writing files. An entry names how many entries the
//! people log had when it was signed. The rules judge the signer as of then, and that number never
//! goes down along a chain.
//!
//! A device that is removed from the account could still sign an entry that names an older people
//! log. It is refused as soon as the chain has an entry from after the removal. So whoever removes a
//! member or a device, or locks the account down, writes one into every chain where that device had a
//! say: the end of a role, a new key, or `seen`, which says nothing else. A removal by an owner
//! reaches every space. Between the entry of the removal and that pass a removed device that can write
//! to the drive could still add an entry where it had a say. That is a moment; when the program stopped
//! in between, it is until an owner connects again or a manager opens the space. The audit shows it.
//!
//! | entry | what | rules |
//! |---|---|---|
//! | `create`, `grant`, `revoke`, `rekey` | roles and keys | azlin-spaces |
//! | `sealed` | the index is sealed under the key of this epoch | here: a manager |
//! | `seen` | nothing: the chain has an entry from after a removal | here: a manager, an owner |

use std::collections::BTreeMap;

use azlin_keys::DirectoryError;
use azlin_policy::Policy;
use azlin_seams::{
    signing_input, AccountId, AccountKind, AccountRole, ChainSeq, DeviceDirectory, DeviceId, Epoch, GroupId, Hash32,
    KeyId, MemberId, MemberKind, MixedVerifier, RestoreEpoch, SpaceId, UnixTime, VerifyAt, VerifyKey,
};
use azlin_spaces::{
    admit, apply, entry_hash, role_caps, verify_entry, AccountView, Grantee, HistoryMode, Payer, RekeyReason,
    SignerFacts, SpaceEntry, SpaceKind, SpaceOp, SpaceRole, SpaceState, SPACE_CHAIN_DOMAIN,
};
use azul_storage::Drive;
use serde::{Deserialize, Serialize};

use crate::{
    keys::{id16, policy, PublicKeys, SecretKeys},
    people::{Device, People},
    util::{b64, conflict, corrupt, create, denied, hex, now, read, unb64, unhex, Result, RECORD_LIMIT},
};

/// An op of a chain in its stored form.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ChainOp {
    Create { manager: String, key: String, uploads: String },
    Grant { member: String, role: String },
    Revoke { member: String },
    /// `index` is the revision the index of the space had: an older one is not taken for it.
    Rekey { epoch: u32, key: String, uploads: String, why: String, index: u64 },
    Sealed { epoch: u32 },
    Seen,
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
    /// The hash of the first entry: what the people log calls this space.
    pub(crate) first: Hash32,
    last_people: u64,
    state: SpaceState,
    /// The number and the hash before for the next entry the rules of azlin-spaces see. They number
    /// their own entries and know nothing of `sealed` and `seen`.
    rules: (u64, Hash32),
    /// The time they were told last: theirs never goes back, and the clocks of two devices may.
    rules_at: u64,
    /// The public key that uploads are sealed to, per epoch: signed with the epoch's entry.
    uploads: BTreeMap<u32, String>,
    /// How many entries the people log had when the newest key was signed.
    epoch_people: u64,
    /// The newest epoch whose key the index is sealed under.
    sealed: u32,
    /// The revision the index had when the newest key was signed.
    index: u64,
    pub(crate) done: Vec<Done>,
}

/// Why somebody who must not read any more has the newest key ([`Chain::known_outside`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outside {
    /// A member or a device is gone.
    Gone,
    /// A join code that carried it was not used.
    UnusedCode,
    /// A recovery code was replaced.
    OldCode,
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

/// The entry in the words of azlin-spaces; `None` for one those rules know nothing of.
fn to_op(key: &str, op: &ChainOp) -> Result<Option<SpaceOp>> {
    let member_of = |text: &str| id16(key, text).map(|id| Grantee::Member(MemberId::from_bytes(id)));
    Ok(Some(match op {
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
        ChainOp::Sealed { .. } | ChainOp::Seen => return Ok(None),
    }))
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
            first: Hash32::ZERO,
            last_people: 0,
            state: SpaceState::new(space, account),
            rules: (0, Hash32::ZERO),
            rules_at: 0,
            uploads: BTreeMap::new(),
            epoch_people: 0,
            sealed: 0,
            index: 0,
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
        if body.seq != self.next || unhex::<32>(&key, &body.prev)? != *self.head.as_bytes() {
            return Err(corrupt(&key, "it does not follow the entry before it"));
        }
        let preimage = signing_input(&SPACE_CHAIN_DOMAIN, &raw);
        let hash = entry_hash(&preimage);
        let signer = DeviceId::from_bytes(id16(&key, &body.by)?);
        let sig = unb64(&key, &entry.sig)?;
        if let ChainOp::Create { uploads, .. } | ChainOp::Rekey { uploads, .. } = &body.what {
            unb64(&key, uploads)?;
        }
        let view = View { people, len: body.people, policy: Policy::defaults(AccountKind::Team) };
        let who = view.facts(&signer).ok_or_else(|| corrupt(&key, "an unknown device signed it"))?;
        match to_op(&key, &body.what)? {
            Some(op) => {
                let (seq, prev) = self.rules;
                let signed = SpaceEntry {
                    space: self.space,
                    seq: ChainSeq::new(seq),
                    prev,
                    hash,
                    epoch: RestoreEpoch::ZERO,
                    signer,
                    op,
                    sig,
                    cosigs: Vec::new(),
                    preimage,
                };
                let at = body.at.max(self.rules_at);
                self.by_the_rules(&key, &signed, &who, &view, UnixTime::from_secs(at))?;
                self.rules = (seq + 1, hash);
                self.rules_at = at;
            }
            None => {
                self.own_entry(&key, &body.what, &who)?;
                let device = people.devices.get(&signer).ok_or_else(|| corrupt(&key, "an unknown device signed it"))?;
                device.keys.verify(&key, SPACE_CHAIN_DOMAIN, &raw, &sig)?;
            }
        }
        // Nothing below fails: an entry is applied whole or not at all.
        if let ChainOp::Create { uploads, .. } | ChainOp::Rekey { uploads, .. } = &body.what {
            self.uploads.insert(self.epoch(), uploads.clone());
            self.epoch_people = body.people;
        }
        match &body.what {
            ChainOp::Create { .. } => {
                self.first = hash;
                self.sealed = 1;
            }
            ChainOp::Rekey { index, .. } => self.index = *index,
            ChainOp::Sealed { epoch } => self.sealed = *epoch,
            _ => {}
        }
        self.head = hash;
        self.last_people = body.people;
        self.next += 1;
        self.done.push(Done { at: body.at, by: who.member, what: body.what });
        Ok(())
    }

    /// Checks an entry with the rules of azlin-spaces and applies it.
    fn by_the_rules(&mut self, key: &str, signed: &SpaceEntry, who: &SignerFacts, view: &View<'_>, at: UnixTime) -> Result<()> {
        let proposal = verify_entry(signed, &Directory(view.people), &MixedVerifier::new(policy()), at)
            .map_err(|why| corrupt(key, why.to_string()))?;
        let admitted = admit(&self.state, &proposal, who, view, at).map_err(|why| denied(why.to_string()))?;
        let mut state = self.state.clone();
        if !apply(&mut state, admitted).applied {
            return Err(corrupt(key, "it does not fit the chain"));
        }
        self.state = state;
        Ok(())
    }

    /// The rules of the entries azlin-spaces does not know.
    fn own_entry(&self, key: &str, what: &ChainOp, who: &SignerFacts) -> Result<()> {
        if self.next == 0 {
            return Err(corrupt(key, "a chain begins with the making of its space"));
        }
        if !who.device_active || !who.member_active {
            return Err(corrupt(key, "a device that is not active signed it"));
        }
        let manages = self.role(&who.member) == Some(SpaceRole::Manager);
        match what {
            ChainOp::Sealed { epoch } if *epoch != self.epoch() || *epoch <= self.sealed => {
                Err(corrupt(key, "the index is not sealed under this key"))
            }
            ChainOp::Sealed { .. } if manages => Ok(()),
            ChainOp::Seen if manages || who.account_role == AccountRole::Owner => Ok(()),
            _ => Err(denied("only a manager of the space does this")),
        }
    }

    /// Appends `what`, signed by `keys`. Checked here first with the rules every reader applies.
    /// `make` is called with the chain as it is, again when another device's entry came in between.
    /// It answers `None` when there is nothing to add any more.
    pub(crate) fn append(
        &mut self,
        drive: &dyn Drive,
        people: &mut People,
        keys: &SecretKeys,
        mut make: impl FnMut(&Chain, &People) -> Result<Option<ChainOp>>,
    ) -> Result<()> {
        for _ in 0..32 {
            people.refresh(drive)?;
            self.refresh(drive, people)?;
            let Some(what) = make(self, people)? else { return Ok(()) };
            let body = Body {
                v: 1,
                space: hex(self.space.as_bytes()),
                seq: self.next,
                prev: hex(self.head.as_bytes()),
                at: now(),
                by: hex(keys.id.as_bytes()),
                people: people.next,
                what,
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
                Ok(Some(what.clone()))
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

    /// The newest epoch whose key the index is sealed under. Lower than [`Chain::epoch`] while a key
    /// change is under way, or stopped.
    pub(crate) fn sealed(&self) -> u32 {
        self.sealed
    }

    /// The revision the index had when the newest key was signed.
    pub(crate) fn index_floor(&self) -> u64 {
        self.index
    }

    /// Whether somebody who must not read any more has the newest key:
    ///
    /// - a member whose role ended ([`SpaceState::rekey_due`]);
    /// - a device that could read when the key was made, or was given a role since, and is removed or
    ///   locked out now;
    /// - whoever has a join code that was given the key and never used, and is closed or too old;
    /// - whoever has a recovery code that was replaced since.
    ///
    /// Then a manager's device gives the space a new key, and nobody writes under the old one.
    pub(crate) fn known_outside(&self, people: &People) -> Option<Outside> {
        let since = self.epoch_people;
        let reads = |id: &MemberId| self.role(id).is_some_and(|role| role_caps(role).can_read());
        let gone = |(id, d): (&DeviceId, &Device)| {
            reads(&d.member) && !people.is_active(id, people.next) && people.was_active_since(id, since)
        };
        if self.state.rekey_due().is_some() || people.devices.iter().any(gone) {
            Some(Outside::Gone)
        } else if people.code_replaced_since(since) {
            Some(Outside::OldCode)
        } else if people.unused_keys_since(since).any(|member| reads(&member)) {
            Some(Outside::UnusedCode)
        } else {
            None
        }
    }

    /// Whether a device that may not act any more could still sign an entry here, as of when it could: a
    /// device of an owner or of a member with a role, and the chain has no entry from after its removal.
    pub(crate) fn seen_due(&self, people: &People) -> bool {
        people.devices.iter().any(|(id, d)| {
            let owner = people.members.get(&d.member).is_some_and(|m| m.owner);
            (owner || self.role(&d.member).is_some())
                && !people.is_active(id, people.next)
                && people.was_active_since(id, self.last_people)
        })
    }

    /// Whether the space has no manager that is a member of the account.
    pub(crate) fn orphaned(&self, people: &People) -> bool {
        !self.roles().iter().any(|(id, role)| *role == SpaceRole::Manager && people.is_member(id, people.next))
    }

    /// How many entries the people log had when the newest key was signed.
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
}

#[cfg(test)]
#[path = "chain_test.rs"]
pub(crate) mod chain_test;
