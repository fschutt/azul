//! Helpers of the tests: a fixed random stream, ids from one byte, people with real keys, and the
//! standard shape of the scenarios.

use std::collections::BTreeMap;

use azul_crypto::kem::{kem_keygen, KemPublic, KemSecret};
use azul_crypto::registry::SUITE_DROP;
use azul_crypto::{Policy, Rng, RngError, SuiteId};

use crate::ids::{GroupId, MemberId};
use crate::limits::TreeLimits;
use crate::reconcile::{reconcile, Inputs, Report};
use crate::shape::Shape;
use crate::tree::{unlock, KeyRing, KeyTree};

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

impl Rng for TestRng {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        if let Some(limit) = self.fail_after {
            if self.drawn + out.len() > limit {
                return Err(RngError);
            }
        }
        for byte in out.iter_mut() {
            *byte = self.next().to_le_bytes()[0];
        }
        self.drawn += out.len();
        Ok(())
    }
}

/// The suite the scenarios use: X25519 and ML-KEM-1024. Suite 3 is slower and has its own test.
pub const FAST: SuiteId = SUITE_DROP;

pub fn g(n: u8) -> GroupId {
    GroupId([n; 16])
}

pub fn m(n: u8) -> MemberId {
    MemberId([n; 16])
}

/// A member with a key pair.
pub struct Person {
    pub id: MemberId,
    pub public: KemPublic,
    pub secret: KemSecret,
}

pub fn person(n: u8, suite: SuiteId, rng: &mut TestRng) -> Person {
    let (public, secret) = kem_keygen(suite, rng).expect("a key pair");
    Person {
        id: m(n),
        public,
        secret,
    }
}

pub fn people(ns: &[u8], rng: &mut TestRng) -> BTreeMap<MemberId, Person> {
    ns.iter().map(|n| (m(*n), person(*n, FAST, rng))).collect()
}

pub fn publics(people: &BTreeMap<MemberId, Person>) -> BTreeMap<MemberId, KemPublic> {
    people
        .iter()
        .map(|(id, p)| (*id, p.public.clone()))
        .collect()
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

/// One `reconcile` with the strongest policy, the fast suite and the default limits.
pub fn run(
    tree: &mut KeyTree,
    ring: &mut KeyRing,
    shape: &Shape,
    members: &BTreeMap<MemberId, KemPublic>,
    rng: &mut TestRng,
) -> Report {
    let limits = TreeLimits::default();
    let policy = Policy::strongest();
    let inputs = Inputs {
        shape,
        members,
        policy: &policy,
        limits: &limits,
        suite: FAST,
        force_rekey: &[],
    };
    reconcile(tree, ring, &inputs, rng).expect("a reconcile")
}

/// What a person reaches in a tree: the groups and epochs of the opened keys.
pub fn reach(tree: &KeyTree, who: &Person) -> Vec<(GroupId, u32)> {
    let opened = unlock(
        tree,
        &who.id,
        &who.secret,
        &Policy::strongest(),
        &TreeLimits::default(),
    );
    assert!(
        opened.failed.is_empty(),
        "failed wraps: {:?}",
        opened.failed
    );
    let mut out = Vec::new();
    for group in opened.ring.groups() {
        for epoch in opened.ring.epochs_of(&group) {
            out.push((group, epoch.get()));
        }
    }
    out
}

pub type People = BTreeMap<MemberId, Person>;

/// The company with its first keys made. `ring` is the ring of the one who made them.
pub struct Scene {
    pub tree: KeyTree,
    pub ring: KeyRing,
    pub shape: Shape,
    pub people: People,
    pub rng: TestRng,
}

impl Scene {
    /// The company of [`company`] with members 1 to 5 and the first run done.
    pub fn new() -> Scene {
        let mut rng = TestRng::new(1);
        let people = people(&[1, 2, 3, 4, 5], &mut rng);
        let mut scene = Scene {
            tree: KeyTree::new(),
            ring: KeyRing::new(),
            shape: company(),
            people,
            rng,
        };
        let report = scene.run();
        assert_eq!(report.created.len(), 4);
        assert!(report.pending.is_empty());
        scene
    }

    /// A reconcile of the scene.
    pub fn run(&mut self) -> Report {
        run(
            &mut self.tree,
            &mut self.ring,
            &self.shape,
            &publics(&self.people),
            &mut self.rng,
        )
    }

    /// What member `n` reaches.
    pub fn reach(&self, n: u8) -> Vec<(GroupId, u32)> {
        reach(&self.tree, &self.people[&m(n)])
    }

    /// The ring member `n` opens from the stored wraps.
    pub fn ring_of(&self, n: u8) -> KeyRing {
        let who = &self.people[&m(n)];
        unlock(
            &self.tree,
            &who.id,
            &who.secret,
            &Policy::strongest(),
            &TreeLimits::default(),
        )
        .ring
    }

    /// A new person with a key, not in any group yet.
    pub fn add_person(&mut self, n: u8) {
        let p = person(n, FAST, &mut self.rng);
        self.people.insert(p.id, p);
    }
}
