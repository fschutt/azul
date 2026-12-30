//! Helpers of the tests: a fixed random stream, ids from one byte, people with real keys, and the
//! standard shape of the scenarios.

use std::collections::BTreeMap;

use azlin_keys::strong::hierarchy::new_group_key;
use azlin_keys::strong::{Signer, StrongKeys};
use azlin_keys::{DeviceId, Entropy, EntropyError, Epoch, GroupId, KeyId, MemberId, Secret};
use azul_crypto::kem::{KemPublic, KemSecret};
use azul_crypto::registry::SUITE_DROP;
use azul_crypto::{Policy, SuiteId};

use crate::error::TreeError;
use crate::limits::TreeLimits;
use crate::reconcile::{reconcile, Inputs, MemberKey, Report, Stands};
use crate::retire::{may_go, InUse};
use crate::shape::Shape;
use crate::tree::{unlock, KeyRing, KeyTree};
use crate::wrap::Slot;

/// An endless stream from a counter (splitmix64). It can be made to fail after some bytes.
pub struct TestRng {
    state: u64,
    pub drawn: usize,
    pub fail_after: Option<usize>,
}

impl TestRng {
    pub fn new(seed: u64) -> TestRng {
        TestRng {
            state: seed,
            drawn: 0,
            fail_after: None,
        }
    }

    fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

impl Entropy for TestRng {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        if let Some(limit) = self.fail_after {
            if self.drawn + out.len() > limit {
                return Err(EntropyError::Exhausted);
            }
        }
        for byte in out.iter_mut() {
            *byte = self.next().to_le_bytes()[0];
        }
        self.drawn += out.len();
        Ok(())
    }
}

/// The suite of the scenarios' keys: X25519 and ML-KEM-1024. Suite 3 is slower and has its own test.
pub const FAST: SuiteId = SUITE_DROP;

pub fn g(n: u8) -> GroupId {
    GroupId::from_bytes([n; 16])
}

pub fn m(n: u8) -> MemberId {
    MemberId::from_bytes([n; 16])
}

/// A member with a key pair.
pub struct Person {
    pub id: MemberId,
    pub public: KemPublic,
    pub secret: KemSecret,
}

pub fn person(n: u8, suite: SuiteId, rng: &mut TestRng) -> Person {
    let (public, secret) = new_group_key(suite, rng).expect("a key pair");
    Person {
        id: m(n),
        public,
        secret,
    }
}

pub fn people(ns: &[u8], rng: &mut TestRng) -> BTreeMap<MemberId, Person> {
    ns.iter().map(|n| (m(*n), person(*n, FAST, rng))).collect()
}

/// The strong keys of a device that signs wraps.
pub fn device_keys(n: u8) -> StrongKeys {
    let (sign, kx) = (
        Secret::from_bytes([n; 32]),
        Secret::from_bytes([n + 100; 32]),
    );
    StrongKeys::from_seeds(&sign, &kx, None).expect("keys")
}

pub fn device(n: u8) -> DeviceId {
    DeviceId::from_bytes([n; 16])
}

/// Everyone (1) over Engineering (2) over Docs team (3), and Sales (4) under Everyone. Anna (1) and
/// Dora (4) are in Docs, Ben (2) in Engineering, Clara (3) in Everyone, Sven (5) in Sales.
pub fn company() -> Shape {
    let mut shape = Shape::new();
    shape.add_group(g(1), None).unwrap();
    shape.add_group(g(2), Some(g(1))).unwrap();
    shape.add_group(g(3), Some(g(2))).unwrap();
    shape.add_group(g(4), Some(g(1))).unwrap();
    shape.add_member(&g(3), m(1)).unwrap();
    shape.add_member(&g(3), m(4)).unwrap();
    shape.add_member(&g(2), m(2)).unwrap();
    shape.add_member(&g(1), m(3)).unwrap();
    shape.add_member(&g(4), m(5)).unwrap();
    shape
}

pub const EVERYONE: u8 = 1;
pub const ENG: u8 = 2;
pub const DOCS: u8 = 3;
pub const SALES: u8 = 4;

pub fn epoch(n: u32) -> Epoch {
    Epoch::new(n).unwrap()
}

pub type People = BTreeMap<MemberId, Person>;

/// The company, its people, and what the log says about their keys.
pub struct Scene {
    pub tree: KeyTree,
    /// What the device has opened that makes the keys and wraps.
    pub ring: KeyRing,
    pub shape: Shape,
    pub people: People,
    /// The key of each member as the log names it.
    pub members: BTreeMap<MemberId, MemberKey>,
    /// How the key of each group stands.
    pub groups: BTreeMap<GroupId, Stands>,
    pub policy: Policy,
    pub limits: TreeLimits,
    pub suite: SuiteId,
    /// The device that makes the keys and wraps, and its keys.
    pub device: DeviceId,
    pub device_keys: StrongKeys,
    pub rng: TestRng,
}

impl Scene {
    /// Any groups. No group has a key, and this device makes them.
    pub fn of(shape: Shape, people: People, rng: TestRng) -> Scene {
        let good = |p: &Person| (p.id, MemberKey::Good(p.public.clone()));
        Scene {
            tree: KeyTree::new(),
            ring: KeyRing::new(),
            members: people.values().map(good).collect(),
            groups: shape.groups().map(|id| (id, Stands::MakeNext)).collect(),
            shape,
            people,
            policy: Policy::strongest(),
            limits: TreeLimits::default(),
            suite: FAST,
            device: device(1),
            device_keys: device_keys(1),
            rng,
        }
    }

    /// The company of [`company`] with members 1 to 5, before the first run.
    pub fn without_keys() -> Scene {
        let mut rng = TestRng::new(1);
        let people = people(&[1, 2, 3, 4, 5], &mut rng);
        Scene::of(company(), people, rng)
    }

    /// The same after the first run: every group has its first key.
    pub fn new() -> Scene {
        let mut scene = Scene::without_keys();
        let report = scene.run();
        assert_eq!(report.keys.len(), 4);
        assert!(report.pending.is_empty() && report.not_made.is_empty());
        scene
    }

    /// The wraps that may go. `in_use` are the keys that a key of a space is sealed to.
    pub fn may_go(&self, in_use: InUse<'_>) -> Vec<Slot> {
        let inputs = Inputs {
            shape: &self.shape,
            members: &self.members,
            groups: &self.groups,
            policy: &self.policy,
            limits: &self.limits,
            suite: self.suite,
            signer: Signer {
                device: &self.device,
                keys: &self.device_keys,
            },
        };
        may_go(&self.tree, &inputs, in_use).expect("a shape without a fault")
    }

    /// Deletes these wraps from the store.
    pub fn delete(&mut self, slots: &[Slot]) {
        for slot in slots {
            assert!(self.tree.wraps.remove(slot).is_some(), "{slot:?}");
        }
    }

    pub fn try_run(&mut self) -> Result<Report, TreeError> {
        let inputs = Inputs {
            shape: &self.shape,
            members: &self.members,
            groups: &self.groups,
            policy: &self.policy,
            limits: &self.limits,
            suite: self.suite,
            signer: Signer {
                device: &self.device,
                keys: &self.device_keys,
            },
        };
        reconcile(&mut self.tree, &mut self.ring, &inputs, &mut self.rng)
    }

    /// A run, and the entries of its keys in the log: they are good now.
    pub fn run(&mut self) -> Report {
        let report = self.try_run().expect("a run");
        for key in &report.keys {
            self.groups.insert(key.group, Stands::Good);
        }
        report
    }

    /// What the log says after somebody left group `n` and all groups above it: their keys are due. This device
    /// makes the next ones.
    pub fn due_from(&mut self, n: u8) {
        for group in self.shape.path_up(&g(n)).unwrap() {
            self.groups.insert(group, Stands::MakeNext);
        }
    }

    /// Member `m` leaves group `n`.
    pub fn leaves(&mut self, member: u8, n: u8) {
        assert!(self.shape.remove_member(&g(n), &m(member)).unwrap());
        self.due_from(n);
    }

    /// What member `n` opens from the stored wraps.
    pub fn ring_of(&self, n: u8) -> KeyRing {
        let who = &self.people[&m(n)];
        let opened = unlock(&self.tree, &[&who.secret], &self.policy).expect("a key");
        assert!(opened.failed.is_empty(), "{:?}", opened.failed);
        opened.ring
    }

    /// The groups and the numbers of the keys that member `n` opens.
    pub fn reach(&self, n: u8) -> Vec<(GroupId, u32)> {
        let ring = self.ring_of(n);
        let held = ring.held().map(|(group, epoch)| (group, epoch.get()));
        held.collect()
    }

    /// Member `n` gets another key, and the log names it.
    pub fn new_key_of(&mut self, n: u8) {
        self.add_person(n);
    }

    /// Somebody with a key, not in any group yet.
    pub fn add_person(&mut self, n: u8) {
        let p = person(n, FAST, &mut self.rng);
        let key = MemberKey::Good(p.public.clone());
        self.members.insert(p.id, key);
        self.people.insert(p.id, p);
    }

    /// The id of the key that member `n` has.
    pub fn id_of(&self, n: u8) -> KeyId {
        KeyId::of_kem(&self.people[&m(n)].public)
    }

    /// The id of the newest key of group `n`.
    pub fn id_of_group(&self, n: u8) -> KeyId {
        KeyId::of_kem(&self.tree.current(&g(n)).expect("a key").public)
    }
}
