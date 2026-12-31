//! Helpers the tests of this crate share (a test-only file, declared under `#[cfg(test)]` in lib.rs):
//! ids and keys built from one byte, and `Kit`, a team log whose entries are applied WITHOUT the
//! permission check (the `Admitted` witness is made by the crate-private constructor), so that the
//! tests of the state, the hash and `apply` need no signatures. The tests of the check build their
//! entries through `admit` (see `admit_tests.rs`).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use azlin_policy::{Policy, PolicyPatch};
use azlin_regbase::{
    CosignedBy, PasskeyId, SealPublic, SignerId, SignerPublic, StrongColumns, Way,
};
use azlin_seams::{
    hash48, AccountId, AccountKind, ChainSeq, DeviceId, Epoch, GroupId, Hash48, KeyId, MemberId,
    MemberKind, RestoreEpoch, Span, Stamp, UnixTime,
};
use azul_crypto::compat::Es256Key;
use azul_crypto::kem::kem_keygen_from_seed;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::sig::sig_public_len;

use crate::account::{account_number, AccountRandom};
use crate::apply::{apply, Actor, Admitted, EntryMeta, Seen};
use crate::authority::Gives;
use crate::carry::CarriedOrder;
use crate::devices::PublicKeys;
use crate::effects::Effects;
use crate::members::AppSpec;
use crate::ops::{
    AppName, EntitlementState, EntitlementVersion, EscrowReason, InviteSecret, Names, NextGroupKey,
    NextMemberKeys, Op, OpName, PolicyScope, WayKeys, Which, Wipe,
};
use crate::passkeys::PasskeyKey;
use crate::roles::Role;
use crate::state::TeamState;
use crate::waiting::When;

/// A stamp.
pub(crate) fn at(secs: u64) -> Stamp {
    UnixTime::from_secs(secs)
}

/// The newest entry is in `after` and not in `before`, and it changed no row. So the chain is one entry further,
/// the past has its place and its stamp, and all the rest is as it was.
pub(crate) fn only_the_chain_moved(before: &TeamState, after: &TeamState) {
    let head = after.head().expect("a head");
    let stamp = after.tip().last_at().expect("a stamp");
    let mut expected = before.clone();
    expected.tip = after.tip().clone();
    expected
        .past
        .note(head.seq, stamp, stamp, &[], &before.groups);
    assert_eq!(*after, expected);
}

/// The random number that the account of the tests drew for itself.
pub(crate) fn random() -> AccountRandom {
    AccountRandom::from_bytes([0xAA; AccountRandom::LEN])
}

/// The account of the tests. Its number belongs to the first device, which is `device(1)`.
pub(crate) fn account() -> AccountId {
    account_number(keys(1).signer(), &random())
}

/// The first entry of an account with the rules of this kind: the owner is `member(1)` with `device(1)`.
pub(crate) fn genesis_op(kind: AccountKind) -> Op {
    Op::Genesis {
        owner: member(1),
        device: device(1),
        member_keys: keys(101),
        device_keys: keys(1),
        random: random(),
        policy: Policy::defaults(kind),
        names_key: names_key(),
    }
}

/// The id of the key of the names in the account of the tests.
pub(crate) fn names_key() -> KeyId {
    KeyId::from_bytes([0x4E; KeyId::LEN])
}

/// The member with this number.
pub(crate) fn member(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

/// The device with this number.
pub(crate) fn device(n: u8) -> DeviceId {
    DeviceId::from_bytes([n; 16])
}

/// The group with this number.
pub(crate) fn group(n: u8) -> GroupId {
    GroupId::from_bytes([n; 16])
}

/// The delegate key with this number: the key that signs out of `keys(n)`.
pub(crate) fn delegate_key(n: u8) -> SignerPublic {
    SignerPublic::new(SUITE_STRONG_1024, &sign_bundle(n)).expect("the length of the suite")
}

fn sign_bundle(n: u8) -> Vec<u8> {
    vec![n; sig_public_len(SUITE_STRONG_1024).expect("the suite signs")]
}

/// The name of the delegate key with this number.
pub(crate) fn key(n: u8) -> SignerId {
    delegate_key(n).id()
}

/// Public keys made from one byte. The key for sealing is a real one, because the check of an entry looks at it.
/// The key for signing is this byte again and again: the signatures of the tests are hashes (`FakeSets`).
pub(crate) fn keys(n: u8) -> PublicKeys {
    static MADE: [OnceLock<PublicKeys>; 256] = [const { OnceLock::new() }; 256];
    let made = MADE[usize::from(n)].get_or_init(|| {
        let suite = SUITE_STRONG_1024;
        let (seal, _) = kem_keygen_from_seed(suite, &[n; 32]).expect("a key pair");
        let columns =
            StrongColumns::new(suite, seal.bytes, sign_bundle(n)).expect("the lengths fit");
        PublicKeys::from_columns(columns).expect("the suite signs")
    });
    made.clone()
}

/// The key for sealing out of `keys(n)`.
pub(crate) fn seal_key(n: u8) -> SealPublic {
    SealPublic::new(SUITE_STRONG_1024, keys(n).columns().kem_pub().to_vec()).expect("a key")
}

/// Public keys whose halves are made from two different bytes.
pub(crate) fn keys_of(sign: u8, seal: u8) -> PublicKeys {
    let seal = keys(seal).columns().kem_pub().to_vec();
    let columns = StrongColumns::new(SUITE_STRONG_1024, seal, sign_bundle(sign));
    PublicKeys::from_columns(columns.expect("the lengths fit")).expect("the suite signs")
}

/// The two public keys of a way back in, made from one byte.
pub(crate) fn way_keys(n: u8) -> WayKeys {
    WayKeys {
        sign: delegate_key(n),
        seal: seal_key(n),
    }
}

/// The passkey of the member with this number.
pub(crate) fn passkey(n: u8) -> Es256Key {
    // Zero is no secret of the curve.
    Es256Key::from_secret(&[n.max(1); 32]).expect("a secret of the curve")
}

/// The name of that passkey.
pub(crate) fn passkey_id(n: u8) -> PasskeyId {
    PasskeyId::new(vec![0x50, n]).expect("a short id")
}

/// The public half of that passkey, as the log lists it.
pub(crate) fn passkey_key(n: u8) -> PasskeyKey {
    /// `SubjectPublicKeyInfo` of a P-256 key, up to the point (RFC 5480).
    const BEFORE_THE_POINT: [u8; 26] = [
        0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08,
        0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
    ];
    let mut spki = BEFORE_THE_POINT.to_vec();
    spki.extend_from_slice(passkey(n).public_sec1());
    PasskeyKey::new(&spki).expect("a key of a passkey")
}

/// A list with the passkeys of these numbers.
pub(crate) fn passkey_list(numbers: &[u8]) -> BTreeMap<PasskeyId, PasskeyKey> {
    numbers
        .iter()
        .map(|n| (passkey_id(*n), passkey_key(*n)))
        .collect()
}

/// `passkeys_set`: the whole list of the member `n`.
pub(crate) fn passkeys_op(n: u8, numbers: &[u8]) -> Op {
    Op::PasskeysSet {
        member: member(n),
        passkeys: passkey_list(numbers),
    }
}

/// `recovery_set`: the set with this number of the member `n`. Each way has the keys that are made from its byte.
pub(crate) fn ways_op(n: u8, number: u32, ways: &[(Way, u8)]) -> Op {
    Op::RecoverySet {
        member: member(n),
        number: Epoch::new(number).expect("the first number is 1"),
        ways: ways.iter().map(|(way, n)| (*way, way_keys(*n))).collect(),
    }
}

/// `member_rekey`: the keys with this number of the member `n`, made from the byte `made_from`.
pub(crate) fn rekey_op(n: u8, number: u32, made_from: u8) -> Op {
    Op::MemberRekey {
        member: member(n),
        keys: NextMemberKeys {
            epoch: Epoch::new(number).expect("the first number is 1"),
            keys: keys(made_from),
        },
    }
}

/// `device_add` without a note.
pub(crate) fn device_add_op(member_n: u8, device_n: u8) -> Op {
    Op::DeviceAdd {
        member: member(member_n),
        device: device(device_n),
        keys: keys(device_n),
        note: None,
    }
}

/// The `order_carry` with these signed bytes of an order in it.
pub(crate) fn carry_op(order: &[u8]) -> Op {
    Op::OrderCarry {
        order: CarriedOrder::read(order).expect("an order that can be carried"),
    }
}

/// `device_remove` of one device, which keeps its files.
pub(crate) fn device_remove_op(device_n: u8) -> Op {
    Op::DeviceRemove {
        which: Which::One {
            device: device(device_n),
        },
        wipe: Wipe::Keep,
    }
}

/// The device with this number, as one who signs along.
pub(crate) fn along(n: u8) -> CosignedBy {
    CosignedBy::Device { device: device(n) }
}

/// The hash of an entry, made from one byte.
pub(crate) fn hash(n: u8) -> Hash48 {
    Hash48::from_bytes([n; 48])
}

/// The hash of a secret, made from one byte.
pub(crate) fn secret_hash(n: u8) -> Hash48 {
    Hash48::from_bytes([n; 48])
}

/// The actor of a device of a member.
pub(crate) fn by(member_n: u8, device_n: u8) -> Actor {
    Actor::Device {
        device: device(device_n),
        member: member(member_n),
    }
}

/// A team log under test: the state, and the position, the hash and the clock of the next entry.
pub(crate) struct Kit {
    pub(crate) state: TeamState,
    seq: u64,
    prev: Hash48,
    now: u64,
}

impl Kit {
    /// An account of this kind with the genesis applied: the owner is `member(1)` with `device(1)`.
    pub(crate) fn new(kind: AccountKind) -> Kit {
        Kit::with_genesis(kind).0
    }

    /// An account of this kind with the genesis applied, and the effects of the genesis.
    pub(crate) fn with_genesis(kind: AccountKind) -> (Kit, Effects) {
        let mut kit = Kit {
            state: TeamState::empty(account()),
            seq: 0,
            prev: Hash48::ZERO,
            now: 1_000,
        };
        let effects = kit.step_with(by(1, 1), Vec::new(), genesis_op(kind), None);
        assert!(effects.applied, "the genesis applies to an empty state");
        (kit, effects)
    }

    /// Sets the leader's clock: the next entry is stamped `secs + 10`.
    pub(crate) fn set_clock(&mut self, secs: u64) {
        self.now = secs;
    }

    /// The leader's stamp of the next entry.
    pub(crate) fn next_stamp(&self) -> Stamp {
        at(self.now + 10)
    }

    /// Applies `op` as the device `device_n` of the member `member_n`.
    pub(crate) fn step(&mut self, member_n: u8, device_n: u8, op: Op) -> Effects {
        self.step_with(by(member_n, device_n), Vec::new(), op, None)
    }

    /// Applies `op` with sealed names.
    pub(crate) fn step_sealed(
        &mut self,
        member_n: u8,
        device_n: u8,
        op: Op,
        sealed: Vec<u8>,
    ) -> Effects {
        self.step_with(by(member_n, device_n), Vec::new(), op, Some(sealed))
    }

    /// Applies `op` with every parameter of the witness.
    pub(crate) fn step_with(
        &mut self,
        actor: Actor,
        cosigners: Vec<MemberId>,
        op: Op,
        sealed: Option<Vec<u8>>,
    ) -> Effects {
        self.step_when(actor, cosigners, op, sealed, When::AtOnce)
    }

    /// Applies `op` as the device `device_n` of the member `member_n`. It counts after `wait`, if nobody stops it.
    /// Nobody was at the keyboard, and nobody signed along.
    pub(crate) fn step_later(&mut self, member_n: u8, device_n: u8, op: Op, wait: Span) -> Effects {
        let from = self.next_stamp().checked_add(wait).expect("a time");
        self.step_when(
            by(member_n, device_n),
            Vec::new(),
            op,
            None,
            When::From(from),
        )
    }

    fn step_when(
        &mut self,
        actor: Actor,
        cosigners: Vec<MemberId>,
        op: Op,
        sealed: Option<Vec<u8>>,
        when: When,
    ) -> Effects {
        let entry_hash = hash48(
            "azlin-teamlog-test-entry",
            &[&self.seq.to_be_bytes(), format!("{op:?}").as_bytes()],
        );
        let meta = EntryMeta {
            account: account(),
            seq: ChainSeq::new(self.seq),
            prev: self.prev,
            hash: entry_hash,
            epoch: RestoreEpoch::ZERO,
            at: self.next_stamp(),
            order: entry_hash,
        };
        self.now += 10;
        let helpers: Vec<CosignedBy> = Vec::new();
        let names = sealed.map(Names::of);
        let admitted = Admitted::new(meta, at(self.now), actor, cosigners, op, names).counting(
            when,
            Gives::Gives,
            helpers,
            Seen::ByNobody,
        );
        let effects = apply(&mut self.state, admitted);
        if effects.applied {
            self.prev = entry_hash;
            self.seq += 1;
        }
        effects
    }

    /// The next entry's meta, for a test that makes an `Admitted` by hand.
    pub(crate) fn next_meta(&self) -> EntryMeta {
        let hash = hash48(
            "azlin-teamlog-test-entry",
            &[&self.seq.to_be_bytes(), b"by hand"],
        );
        EntryMeta {
            account: account(),
            seq: ChainSeq::new(self.seq),
            prev: self.prev,
            hash,
            epoch: RestoreEpoch::ZERO,
            at: self.next_stamp(),
            order: hash,
        }
    }

    /// Invites `member(n)` with `role`, into `groups`, as the owner.
    pub(crate) fn invite(&mut self, n: u8, role: Role, groups: &[u8]) -> Effects {
        self.step(
            1,
            1,
            Op::MemberInvite {
                member: member(n),
                kind: MemberKind::Person,
                role,
                invite_hash: secret_hash(n),
                groups: groups.iter().map(|g| group(*g)).collect(),
                app: None,
            },
        )
    }

    /// Joins `member(n)` with `device(n)`.
    pub(crate) fn join(&mut self, n: u8) -> Effects {
        self.step(
            n,
            n,
            Op::MemberJoin {
                member: member(n),
                device: device(n),
                member_keys: keys(n),
                device_keys: keys(n.wrapping_add(50)),
                secret: InviteSecret([n; 32]),
            },
        )
    }

    /// Invites `member(n)` and joins it: an Active member with one Active device.
    pub(crate) fn enrol(&mut self, n: u8, role: Role, groups: &[u8]) {
        assert!(self.invite(n, role, groups).applied);
        assert!(self.join(n).applied);
    }

    /// Creates `group(n)` under `parent`, as the owner.
    pub(crate) fn make_group(&mut self, n: u8, parent: Option<u8>) -> Effects {
        self.step(
            1,
            1,
            Op::GroupCreate {
                group: group(n),
                parent: parent.map(group),
            },
        )
    }
}

/// A business account with every kind of row in it: groups (three, nested), members of every state,
/// devices of every state, a group patch, a delegation, the escrow, the audit key, an entitlement, a
/// waiting escrow opening, a passkey, a paper, the key of a group and a refused device. The base of the
/// state-hash tests.
pub(crate) fn rich_business() -> Kit {
    let mut kit = Kit::new(AccountKind::Business);
    assert!(kit.make_group(11, None).applied);
    assert!(
        kit.step_sealed(
            1,
            1,
            Op::GroupCreate {
                group: group(12),
                parent: Some(group(11)),
            },
            vec![1, 2, 3],
        )
        .applied
    );
    assert!(kit.make_group(13, Some(11)).applied);
    // m2: an admin; m3: a group admin; m4: invited only; m5: suspended; m6: removed.
    kit.enrol(2, Role::Member, &[12]);
    assert!(
        kit.step(
            1,
            1,
            Op::MemberRole {
                member: member(2),
                role: Role::Admin,
                admin_scope: None,
            },
        )
        .applied
    );
    kit.enrol(3, Role::Member, &[13]);
    assert!(
        kit.step(
            1,
            1,
            Op::MemberRole {
                member: member(3),
                role: Role::GroupAdmin,
                admin_scope: Some(group(11)),
            },
        )
        .applied
    );
    assert!(kit.invite(4, Role::Guest, &[]).applied);
    // m9: an app principal, invited (it has an expiry and a scope).
    let mut scopes = std::collections::BTreeSet::new();
    scopes.insert(AppName::new("notes").expect("a valid app name"));
    assert!(
        kit.step(
            1,
            1,
            Op::MemberInvite {
                member: member(9),
                kind: MemberKind::App,
                role: Role::Member,
                invite_hash: secret_hash(9),
                groups: std::collections::BTreeSet::new(),
                app: Some(AppSpec {
                    scopes,
                    expires_at: Some(at(7_000_000)),
                }),
            },
        )
        .applied
    );
    kit.enrol(5, Role::Member, &[]);
    assert!(
        kit.step(1, 1, Op::MemberSuspend { member: member(5) })
            .applied
    );
    kit.enrol(6, Role::Member, &[13]);
    assert!(
        kit.step(1, 1, Op::MemberRemove { member: member(6) })
            .applied
    );
    // m2 adds its own device (Active at once); the owner adds one for m3 without a passkey (it waits for a day).
    assert!(kit.step(2, 2, device_add_op(2, 7)).applied);
    assert!(
        kit.step_later(1, 1, device_add_op(3, 8), Span::hours(24))
            .applied
    );
    // A device of m3 is removed.
    assert!(kit.step(1, 1, device_remove_op(3)).applied);
    // A patch of a group's policy, and a membership.
    let patch = PolicyPatch {
        credential_ttl: Some(azlin_seams::Span::minutes(30)),
        ..PolicyPatch::none()
    };
    assert!(
        kit.step(
            1,
            1,
            Op::PolicySet {
                scope: PolicyScope::Group(group(12)),
                patch,
            },
        )
        .applied
    );
    assert!(
        kit.step(
            1,
            1,
            Op::GroupMember {
                group: group(13),
                member: member(4),
                present: true,
            },
        )
        .applied
    );
    assert!(
        kit.step(
            1,
            1,
            Op::MemberManaged {
                member: member(2),
                managed: false,
            },
        )
        .applied
    );
    let mut ops = std::collections::BTreeSet::new();
    ops.insert(OpName::MemberSuspend);
    assert!(
        kit.step(
            1,
            1,
            Op::Delegate {
                key: delegate_key(40),
                ops,
                expires: Some(at(9_000_000)),
            },
        )
        .applied
    );
    assert!(
        kit.step(
            1,
            1,
            Op::EscrowSet {
                escrow_pub: seal_key(0xE5),
                holders: [member(1), member(2)].into_iter().collect(),
            },
        )
        .applied
    );
    assert!(
        kit.step(
            1,
            1,
            Op::AuditKeySet {
                audit_pub: seal_key(0xA7)
            }
        )
        .applied
    );
    assert!(
        kit.step_with(
            Actor::Payments,
            Vec::new(),
            Op::Entitlement {
                version: EntitlementVersion(3),
                state: EntitlementState::Active,
                quota: azlin_seams::ByteCount::gib(100),
                seats: 25,
            },
            None,
        )
        .applied
    );
    let open = Op::EscrowOpen {
        member: member(2),
        reason: EscrowReason::LegalRequest,
    };
    assert!(kit.step_later(1, 1, open, Span::hours(72)).applied);
    // m2 has a passkey, a paper and the second keys; the group 12 has its first key; the owner refused a device.
    assert!(kit.step(2, 2, passkeys_op(2, &[2])).applied);
    assert!(kit.step(2, 2, ways_op(2, 1, &[(Way::Code, 60)])).applied);
    assert!(kit.step(2, 2, rekey_op(2, 2, 62)).applied);
    let group_key = Op::GroupRekey {
        group: group(12),
        keys: NextGroupKey {
            epoch: Epoch::FIRST,
            public: seal_key(63),
        },
    };
    assert!(kit.step(1, 1, group_key).applied);
    let refuse = Op::DeviceRefuse {
        device: device(64),
        key: key(64),
    };
    assert!(kit.step(1, 1, refuse).applied);
    assert!(
        kit.step(
            2,
            2,
            Op::App {
                name: AppName::new("notes").expect("a valid app name"),
                body: vec![1, 2, 3],
            },
        )
        .applied
    );
    kit
}
