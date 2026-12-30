//! A metadata group for the checks of this module: a registry, voters that can open their own sealed
//! copies, a signed map's worth of anchors, and a leader that does what the plan says. The keys and the
//! signatures are real; only the seal is a double ([`Vault`]).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use azlin_creds::{Certificate, SeedSigner};
use azlin_keys::{Entropy, UnixTime};
use azlin_regbase::{
    AnchorSet, AnchorsFrom, DocumentKey, KeyEpoch, KeyWindow, LeaderTime, LogIndex, MetaGroupId,
    SealedBlob, SignerId, SignerPublic, VoterId,
};

use crate::account::{AccountRefusal, AccountWrite, KeyRevocationOutcome};
use crate::apply::{Applied, ApplyCtx, Sure};
use crate::keys::{
    apply_key, identity_command, make_credential_key, open_identity, open_live, plan_rotation,
    reseal_command, sweep_keys, try_waiting_key, EpochPin, HolderError, KeyCmd, KeyError,
    KeyHolder, KeyOutcome, KeyPins, KeyRows, KeySweep, LiveKey, Pinned, RotationPlan,
    RotationRules, SealLabel, KEY_ROWS_KEPT,
};
use crate::rows::{KeyEpochRow, KeyKind, KeyState, VoterSet};
use crate::store::{Change, MemRegistry, RegistryRead, RegistryStore};
use crate::testkit::{
    end_group_key, filler_signer, from_map, map_mark, signing_key, SeededEntropy,
};

/// The group of the checks.
pub const GROUP: MetaGroupId = MetaGroupId::FIRST;

/// A second the checks count from: 15 January 2027, midnight.
pub const BASE: u64 = 1_799_971_200;

/// The seconds of a day.
pub const DAY: u64 = 86_400;

/// The second `secs` of day `n`.
pub fn at(n: u64, secs: u64) -> LeaderTime {
    UnixTime::from_secs(BASE + n * DAY + secs)
}

/// The voter with this number.
pub fn v(n: u64) -> VoterId {
    VoterId::new(n)
}

/// The key number `n`.
pub fn e(n: u32) -> KeyEpoch {
    KeyEpoch::new(n)
}

/// The voters with these numbers.
pub fn voters(numbers: &[u64]) -> VoterSet {
    VoterSet::new(numbers.iter().copied().map(VoterId::new).collect()).unwrap()
}

/// What the sealed copies of all voters hold. A copy is a ticket: eight bytes of a number. The label and the
/// secret key are looked up under it, so a test can see that the registry holds nothing but tickets.
#[derive(Clone, Default)]
pub struct Vault {
    copies: Rc<RefCell<BTreeMap<u64, (SealLabel, Vec<u8>)>>>,
    /// The servers that the newest signed map does not name as ones that may vote.
    removed: Rc<RefCell<BTreeSet<VoterId>>>,
}

impl Vault {
    /// The newest map does not name this server any more.
    pub fn remove(&self, server: VoterId) {
        self.removed.borrow_mut().insert(server);
    }

    /// For whom each copy was made, in the order in which they were made.
    pub fn sealed_to(&self) -> Vec<VoterId> {
        let copies = self.copies.borrow();
        copies.values().map(|(label, _)| label.voter).collect()
    }

    /// The holder of this voter's node key.
    pub fn holder(&self, me: VoterId) -> TestHolder {
        TestHolder {
            me,
            vault: self.clone(),
            answers: true,
        }
    }

    /// The secret key bytes of every copy that was ever made.
    pub fn secrets(&self) -> Vec<Vec<u8>> {
        self.copies
            .borrow()
            .values()
            .map(|(_, secret)| secret.clone())
            .collect()
    }

    /// The ticket a blob is.
    fn ticket(blob: &SealedBlob) -> Option<u64> {
        let bytes: [u8; 8] = blob.as_bytes().try_into().ok()?;
        Some(u64::from_be_bytes(bytes))
    }
}

/// The double of [`KeyHolder`] for one voter.
pub struct TestHolder {
    me: VoterId,
    vault: Vault,
    /// Whether the program with the node's key answers at all.
    pub answers: bool,
}

impl KeyHolder for TestHolder {
    fn me(&self) -> VoterId {
        self.me
    }

    fn open_own(&self, label: &SealLabel, blob: &SealedBlob) -> Result<DocumentKey, HolderError> {
        if !self.answers {
            return Err(HolderError::Unavailable);
        }
        let copies = self.vault.copies.borrow();
        let copy = Vault::ticket(blob).and_then(|ticket| copies.get(&ticket));
        let Some((sealed_as, secret)) = copy else {
            return Err(HolderError::Broken);
        };
        if sealed_as.voter != self.me {
            return Err(HolderError::NotForMe);
        }
        if sealed_as.to_bytes() != label.to_bytes() {
            return Err(HolderError::Broken);
        }
        Ok(DocumentKey::from_secret(secret)?)
    }

    fn seal_to(
        &self,
        label: &SealLabel,
        key: &DocumentKey,
        _ent: &mut dyn Entropy,
    ) -> Result<SealedBlob, HolderError> {
        if !self.answers {
            return Err(HolderError::Unavailable);
        }
        if self.vault.removed.borrow().contains(&label.voter) {
            return Err(HolderError::UnknownVoter);
        }
        let mut copies = self.vault.copies.borrow_mut();
        let ticket = copies.len() as u64 + 1;
        copies.insert(ticket, (*label, key.secret().to_vec()));
        Ok(SealedBlob::new(ticket.to_be_bytes().to_vec()).unwrap())
    }
}

/// Identity key `n` of the checks: the same one each time.
pub fn identity_key(n: u8) -> DocumentKey {
    signing_key(0xa0 + n)
}

/// A window of the map for a key: from the base day on, without an end.
pub fn window(public: &SignerPublic) -> KeyWindow {
    KeyWindow {
        public: public.clone(),
        not_before: at(0, 0),
        not_after: None,
        revoked_from: None,
    }
}

/// The numbers the first map of a cluster names: no key was ever made.
pub fn numbers_of_a_first_map(group: MetaGroupId) -> KeyPins {
    KeyPins::of(group, map_mark(1), EpochPin::NONE_YET, EpochPin::NONE_YET)
}

/// The group: its registry, the voters' copies, and what the leader remembers outside the registry.
#[derive(Clone)]
pub struct World {
    /// The registry.
    pub reg: MemRegistry,
    /// What the sealed copies hold.
    pub vault: Vault,
    /// The leader's pins.
    pub pins: KeyPins,
    /// The voter that leads.
    pub leader: VoterId,
    /// The schedule.
    pub rules: RotationRules,
    /// The random bytes of the new keys.
    pub ent: SeededEntropy,
    /// The number of the last entry.
    pub index: u64,
}

impl World {
    /// A group of these voters that has no key yet; the map names identity key 1.
    pub fn new(numbers: &[u64]) -> World {
        let mut reg = MemRegistry::default();
        reg.seed(&[
            Change::PutVoters(voters(numbers)),
            Change::PutAnchors(AnchorSet {
                identity: vec![(GROUP, window(identity_key(1).public()))],
                from: from_map(1),
                ..AnchorSet::empty()
            }),
        ]);
        World {
            reg,
            vault: Vault::default(),
            pins: numbers_of_a_first_map(GROUP),
            leader: v(numbers.first().copied().unwrap_or(1)),
            rules: RotationRules::DEFAULT,
            ent: SeededEntropy::new(0x5f_0001),
            index: 0,
        }
    }

    /// A group of these voters on day 0: identity key 1 is in and credential key 1 signs.
    pub fn founded(numbers: &[u64]) -> World {
        let mut world = World::new(numbers);
        assert_eq!(world.install(1, 1, at(0, 0)), KeyOutcome::Done);
        world.lead(at(0, 0));
        assert_eq!(world.active(), Some(e(1)), "the first key signs");
        world
    }

    /// The leader's holder.
    pub fn holder(&self) -> TestHolder {
        self.vault.holder(self.leader)
    }

    /// The leader's pins, as the functions take them.
    pub fn pinned(&self) -> Pinned {
        Pinned::Known(self.pins)
    }

    /// The entry after the last one, at this time.
    pub fn ctx(&mut self, now: LeaderTime) -> ApplyCtx {
        self.index += 1;
        ApplyCtx::new(GROUP, LogIndex::new(self.index), now, Sure::Agreed)
    }

    /// Applies a command and commits it. After each one the rules that hold for every way are checked, and
    /// the leader raises its pins.
    pub fn applied(&mut self, cmd: &KeyCmd, now: LeaderTime) -> Applied<KeyOutcome> {
        let ctx = self.ctx(now);
        let applied = apply_key(&self.reg, &ctx, cmd).unwrap();
        if applied.reply != KeyOutcome::Done {
            assert!(applied.changes.is_empty(), "{:?} changes", applied.reply);
        }
        self.reg.commit(&applied.changes).unwrap();
        self.look();
        applied
    }

    /// [`World::applied`], only the answer.
    pub fn apply(&mut self, cmd: &KeyCmd, now: LeaderTime) -> KeyOutcome {
        self.applied(cmd, now).reply
    }

    /// The id of a key; for a number that no key has, an id that no key has.
    pub fn key_id(&self, kind: KeyKind, epoch: u32) -> SignerId {
        let rows = KeyRows::read(&self.reg, GROUP).unwrap();
        let row = rows.find(kind, e(epoch));
        row.map_or_else(|| filler_signer(0xee).id(), |row| row.public.id())
    }

    /// Applies the operator's word that this key is over, and commits it.
    pub fn revoke_applied(
        &mut self,
        key: SignerId,
        now: LeaderTime,
    ) -> Applied<KeyRevocationOutcome> {
        let ctx = self.ctx(now);
        let applied = end_group_key(&self.reg, &ctx, key).unwrap();
        self.reg.commit(&applied.changes).unwrap();
        self.look();
        applied
    }

    /// The same for the key with this number, only the answer.
    pub fn revoke(
        &mut self,
        kind: KeyKind,
        epoch: u32,
        now: LeaderTime,
    ) -> Result<AccountWrite, AccountRefusal> {
        let key = self.key_id(kind, epoch);
        match self.revoke_applied(key, now).reply {
            KeyRevocationOutcome::Done(done) => {
                assert_eq!(done.key, key);
                Ok(done.write)
            }
            KeyRevocationOutcome::Refused(why) => Err(why),
        }
    }

    /// Checks the rules and raises the pins.
    fn look(&mut self) {
        assert_sound(&self.reg);
        let rows = KeyRows::read(&self.reg, GROUP).unwrap();
        self.pins = self.pins.raised_by(&rows);
    }

    /// The tick.
    pub fn sweep(&mut self, now: LeaderTime) -> KeySweep {
        let ctx = self.ctx(now);
        let applied = sweep_keys(&self.reg, &ctx).unwrap();
        self.reg.commit(&applied.changes).unwrap();
        self.look();
        applied.reply
    }

    /// Brings identity key `key` in under the number `epoch`.
    pub fn install(&mut self, key: u8, epoch: u32, now: LeaderTime) -> KeyOutcome {
        let cmd = self.identity(key, epoch);
        self.apply(&cmd, now)
    }

    /// The command that brings identity key `key` in under the number `epoch`.
    pub fn identity(&mut self, key: u8, epoch: u32) -> KeyCmd {
        identity_command(
            &self.reg,
            &self.vault.holder(self.leader),
            GROUP,
            e(epoch),
            identity_key(key),
            self.pins.pin(KeyKind::Identity),
            &mut self.ent,
        )
        .unwrap()
    }

    /// What the leader has to do now.
    pub fn plan(&self, now: LeaderTime) -> RotationPlan {
        plan_rotation(&self.reg, GROUP, now, &self.rules, &self.pinned()).unwrap()
    }

    /// The new credential key the plan of now asks for.
    pub fn new_key(&mut self, now: LeaderTime) -> KeyCmd {
        let stage = self.plan(now).stage.expect("the plan asks for a key");
        let holder = self.holder();
        let identity = open_identity(&self.reg, &holder, GROUP, &self.pinned()).unwrap();
        make_credential_key(&self.reg, &holder, &identity, GROUP, &stage, &mut self.ent).unwrap()
    }

    /// Tries the waiting key.
    pub fn tried(&mut self, now: LeaderTime) -> KeyCmd {
        let (holder, pinned) = (self.holder(), self.pinned());
        try_waiting_key(&self.reg, &holder, GROUP, &pinned, now, &mut self.ent).unwrap()
    }

    /// Does everything the plan says at this moment, until it says nothing more, and gives the commands that
    /// were needed. What only the operator can do stays open.
    pub fn lead(&mut self, now: LeaderTime) -> Vec<KeyCmd> {
        let mut acts = Vec::new();
        for _ in 0..8 {
            let plan = self.plan(now);
            let mut commands = Vec::new();
            for epoch in plan.retire {
                commands.push(KeyCmd::Retire { epoch });
            }
            for missing in plan.reseal {
                let (holder, pinned) = (self.holder(), self.pinned());
                let cmd =
                    reseal_command(&self.reg, &holder, GROUP, missing, &pinned, &mut self.ent);
                commands.push(cmd.unwrap());
            }
            if plan.stage.is_some() {
                commands.push(self.new_key(now));
            }
            if plan.probe.is_some() {
                commands.push(self.tried(now));
            }
            if let Some(epoch) = plan.activate {
                commands.push(KeyCmd::Activate { epoch });
            }
            if commands.is_empty() {
                return acts;
            }
            for cmd in commands {
                assert_eq!(self.apply(&cmd, now), KeyOutcome::Done, "{cmd:?}");
                acts.push(cmd);
            }
        }
        panic!("the plan does not come to an end: {:?}", self.plan(now));
    }

    /// Opens the active key as this voter, with the leader's pins.
    pub fn open(&self, voter: u64) -> Result<LiveKey, KeyError> {
        open_live(
            &self.reg,
            &self.vault.holder(v(voter)),
            GROUP,
            &self.pinned(),
        )
    }

    /// The number of the active credential key.
    pub fn active(&self) -> Option<KeyEpoch> {
        let rows = KeyRows::read(&self.reg, GROUP).unwrap();
        rows.active(KeyKind::Credential).map(|row| row.epoch)
    }

    /// One row.
    pub fn row(&self, kind: KeyKind, epoch: u32) -> KeyEpochRow {
        let rows = KeyRows::read(&self.reg, GROUP).unwrap();
        rows.find(kind, e(epoch)).cloned().expect("the row")
    }

    /// The state of credential key `epoch`.
    pub fn state(&self, epoch: u32) -> KeyState {
        self.row(KeyKind::Credential, epoch).state
    }

    /// Writes a row as it is, past every rule: for a registry that is damaged or older.
    pub fn force_row(&mut self, row: KeyEpochRow) {
        self.reg.seed(&[Change::PutKeyEpoch(row)]);
    }

    /// The voters are these now.
    pub fn set_voters(&mut self, numbers: &[u64]) {
        self.reg
            .commit(&[Change::PutVoters(voters(numbers))])
            .unwrap();
    }

    /// The map names these identity keys now, each from the base day on.
    pub fn name_identities(&mut self, keys: &[u8]) {
        let windows = keys.iter().map(|n| window(identity_key(*n).public()));
        self.set_windows(windows.collect());
    }

    /// The next map names the identity keys of the group with these windows. The servers have checked it, and
    /// the leader has written its anchors into the registry.
    pub fn set_windows(&mut self, windows: Vec<KeyWindow>) {
        let mut anchors = self.reg.anchors().unwrap();
        anchors.identity = windows.into_iter().map(|w| (GROUP, w)).collect();
        let map = map_mark(self.pins.map().number().get() + 1);
        anchors.from = AnchorsFrom::Map(map);
        self.pins = self.pins.raised_to(&KeyPins::of(
            GROUP,
            map,
            EpochPin::NONE_YET,
            EpochPin::NONE_YET,
        ));
        self.reg.commit(&[Change::PutAnchors(anchors)]).unwrap();
    }
}

/// The registry of an older day, with what the servers remember today.
pub fn restored(copy: &World, today: &World) -> World {
    let mut world = today.clone();
    world.reg = copy.reg.clone();
    world
}

/// The certificate a stage command carries.
pub fn cert_of(cmd: &KeyCmd) -> &Certificate {
    match cmd {
        KeyCmd::StageCredential { cert, .. } => cert,
        other => panic!("not a stage: {other:?}"),
    }
}

/// A stage command with a certificate of the checks' own choice: identity key `identity`, this number and
/// window, credential key `key`, sealed to these voters.
pub fn stage_with(
    world: &mut World,
    identity: u8,
    key: DocumentKey,
    epoch: u32,
    from: LeaderTime,
    until: LeaderTime,
    numbers: &[u64],
) -> KeyCmd {
    let signer = SeedSigner::new(identity_key(identity));
    let cert = azlin_creds::certify(
        &signer,
        GROUP,
        e(epoch),
        key.public().clone(),
        from,
        until,
        &mut world.ent,
    )
    .unwrap();
    let holder = world.holder();
    let sealed = numbers
        .iter()
        .map(|n| {
            let label = SealLabel {
                group: GROUP,
                kind: KeyKind::Credential,
                epoch: e(epoch),
                voter: v(*n),
            };
            let blob = holder.seal_to(&label, &key, &mut world.ent).unwrap();
            (v(*n), blob)
        })
        .collect();
    KeyCmd::StageCredential {
        cert,
        sealed,
        seen: EpochPin::NONE_YET,
    }
}

/// The rules that hold in every state, whatever came before: at most one active key, one before it and one
/// waiting of each kind; sealed copies exactly for the keys that sign or wait; and a bounded number of rows.
pub fn assert_sound(reg: &MemRegistry) {
    let rows = reg.key_epochs(GROUP).unwrap();
    for kind in KeyKind::VARIANTS.iter().copied() {
        let count = |states: &[KeyState]| {
            rows.iter()
                .filter(|row| row.kind == kind && states.contains(&row.state))
                .count()
        };
        assert!(count(&[KeyState::Active]) <= 1, "active: {rows:?}");
        assert!(count(&[KeyState::Previous]) <= 1, "previous: {rows:?}");
        assert!(
            count(&[KeyState::Staged, KeyState::Probed]) <= 1,
            "waiting: {rows:?}"
        );
        assert!(count(KeyState::VARIANTS) <= KEY_ROWS_KEPT, "too many rows");
    }
    for row in &rows {
        let in_use = matches!(
            row.state,
            KeyState::Staged | KeyState::Probed | KeyState::Active
        );
        assert_eq!(!row.sealed.is_empty(), in_use, "sealed copies: {row:?}");
    }
}
