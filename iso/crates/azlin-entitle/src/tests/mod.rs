//! The tests of azlin-entitle: checks N1 to N24 of the lane brief (`W1-S13a.md` section 6), each named with its number.
//! Every test enters through the public API (`Ledger`, `daily_pass`, `sign`, `Outbox`, `hand_over`), never a private
//! helper: this module uses only what `lib.rs` exports.
//!
//! The doubles are here: [`MapDouble`] is a keycert `MapKeys` that knows a few map keys (the real one is S42-INT's),
//! [`Rng`] is the seeded generator of the property tests (no `rand`, no `proptest` in wave 1), and `book()` is a plan
//! table with five tiers. The registry double and the fault model of the simulation are `crate::sim`.

use azlin_keycert::{
    document_verifier, signing_input, Cert, Directory, DocumentKey, Domain, KeySigner, MapKeyId,
    MapKeyRefusal, MapKeys, MemorySigner, Name, Role, SignatureSet, SignerPublic, SignerRevocation,
    Statement,
};
use azlin_keys::{Entropy, EntropyError};
use azlin_proto::units::{AnyClock, ByteSize, Days, UnixSecs};

use crate::{
    AccountId, AccountState, Day, Event, EventId, Features, Kind, Ledger, MemStore, PlanFacts,
    PlanTable, Regions, ServiceTime, Source, SourceKind, TierId,
};

mod crash_tests;
mod daily_tests;
mod ledger_tests;
mod model_tests;
mod outbox_tests;
mod shape_tests;
mod sign_tests;
mod sim_tests;
mod store_tests;
mod types_tests;

pub(super) fn day(n: u32) -> Day {
    Day::new(n)
}

pub(super) fn acct(n: u8) -> AccountId {
    AccountId::from_bytes([n; 16])
}

pub(super) fn tier(text: &str) -> TierId {
    TierId::new(text).unwrap()
}

/// A once-only id: the SHA-256 of a number, so ids look like hashes and never collide.
pub(super) fn eid(n: u64) -> EventId {
    EventId::from_bytes(azlin_proto::sha256(&n.to_be_bytes()))
}

pub(super) fn secs(n: i64) -> ServiceTime {
    UnixSecs::new(n)
}

pub(super) fn at(n: i64) -> UnixSecs<AnyClock> {
    UnixSecs::new(n)
}

/// `PeriodGranted` of `days` days in tier `t` for account `a`, once-only id `id`, from a token.
pub(super) fn grant(a: u8, t: &str, days: u32, id: u64) -> Event {
    Event::PeriodGranted {
        account: acct(a),
        tier: tier(t),
        days: Days::new(days),
        source: Source {
            id: eid(id),
            kind: SourceKind::Token,
        },
    }
}

/// `PeriodReduced` (a refund, id `id`) of `days` days undoing the grant `of`.
pub(super) fn reduce(a: u8, days: u32, id: u64, of: u64) -> Event {
    Event::PeriodReduced {
        account: acct(a),
        days: Days::new(days),
        source: Source {
            id: eid(id),
            kind: SourceKind::Refund,
        },
        of: eid(of),
    }
}

/// `TierChanged` to tier `t`, once-only id `id`, from the store.
pub(super) fn change(a: u8, t: &str, id: u64) -> Event {
    Event::TierChanged {
        account: acct(a),
        tier: tier(t),
        source: Source {
            id: eid(id),
            kind: SourceKind::Store,
        },
    }
}

pub(super) fn invite(a: u8, t: &str, until: Option<u32>) -> Event {
    Event::Invited {
        account: acct(a),
        tier: tier(t),
        until: until.map(day),
    }
}

pub(super) fn plan(
    kind: Kind,
    seats: u32,
    quota_gb: u64,
    retention_days: u32,
    features: &[&str],
    regions: &[u16],
) -> PlanFacts {
    PlanFacts {
        kind,
        seats,
        quota: ByteSize::gb(quota_gb),
        retention: Days::new(retention_days),
        features: Features::new(features.iter().copied()).unwrap(),
        regions_allowed: Regions::new(regions.iter().copied()).unwrap(),
    }
}

/// Five tiers: two personal, a family, a team and a business plan.
pub(super) fn book() -> PlanTable {
    let mut table = PlanTable::new();
    let all = [
        ("P1", plan(Kind::Personal, 1, 1_000, 30, &[], &[1])),
        ("P2", plan(Kind::Personal, 1, 2_000, 30, &[], &[1, 2])),
        ("F2", plan(Kind::Family, 5, 2_000, 60, &["team"], &[1, 2])),
        (
            "T5",
            plan(
                Kind::Team,
                25,
                5_000,
                90,
                &["audit", "sso", "team"],
                &[1, 2, 3],
            ),
        ),
        (
            "B10",
            plan(
                Kind::Business,
                100,
                10_000,
                365,
                &[
                    "audit",
                    "escrow",
                    "lock",
                    "requests",
                    "residency_choice",
                    "sso",
                    "team",
                ],
                &[1, 2, 3, 4],
            ),
        ),
    ];
    for (name, facts) in all {
        table.insert(tier(name), facts).unwrap();
    }
    table
}

/// A ledger over a fresh in-memory store.
pub(super) fn ledger(book: &PlanTable) -> Ledger<'_, MemStore, PlanTable> {
    Ledger::new(MemStore::new(), book)
}

/// The stored state of account `a`, which must exist.
pub(super) fn state(l: &Ledger<'_, MemStore, PlanTable>, a: u8) -> AccountState {
    l.state(&acct(a)).unwrap().unwrap()
}

/// The random source of a test: it always gives the same bytes in the same order.
struct Drawn(Rng);

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for chunk in out.chunks_mut(8) {
            chunk.copy_from_slice(&self.0.next_u64().to_le_bytes()[..chunk.len()]);
        }
        Ok(())
    }
}

/// The in-memory signer of key number `n`: the same key each time, another one for another number.
pub(super) fn signer(n: u8) -> MemorySigner {
    let mut ent = Drawn(Rng(u64::from(n)));
    let key = DocumentKey::generate(&mut ent).unwrap();
    MemorySigner::new(key, Box::new(ent))
}

/// A keycert `MapKeys` that knows a few map key generations (valid for ever): the double of S42-INT's chain. It
/// frames the input with `signing_input` (the production `MapKeys` does the same) and checks both signatures.
pub(super) struct MapDouble {
    keys: Vec<(MapKeyId, SignerPublic)>,
}

impl MapDouble {
    pub(super) fn new() -> MapDouble {
        MapDouble { keys: Vec::new() }
    }

    pub(super) fn with(mut self, id: &str, signer: &MemorySigner) -> MapDouble {
        self.keys
            .push((MapKeyId::new(id).unwrap(), signer.public_key().clone()));
        self
    }
}

impl MapKeys for MapDouble {
    fn verify(
        &self,
        voucher: &MapKeyId,
        domain: &Domain,
        message: &[u8],
        sig: &SignatureSet,
        _at: UnixSecs<AnyClock>,
    ) -> Result<(), MapKeyRefusal> {
        let (_, key) = self
            .keys
            .iter()
            .find(|(id, _)| id == voucher)
            .ok_or(MapKeyRefusal::UnknownKey)?;
        key.check(&document_verifier(), &signing_input(domain, message), sig)
            .map_err(|_| MapKeyRefusal::BadSignature)
    }
}

/// The statement that `key` is the `role` key of `generation`, valid in `[not_before, not_after)` seconds.
pub(super) fn statement(
    role: Role,
    generation: u32,
    key: &MemorySigner,
    not_before: i64,
    not_after: Option<i64>,
    label: &str,
) -> Statement {
    Statement {
        role,
        generation,
        key: key.public_key().clone(),
        not_before: at(not_before),
        not_after: not_after.map(at),
        name: Name::new(label).unwrap(),
    }
}

/// A directory that trusts map key generation `g1` (the signer `map`) and holds `certs` and `revocations`.
pub(super) fn directory(
    map: &MemorySigner,
    certs: Vec<Statement>,
    revocations: Vec<(Role, &MemorySigner, i64)>,
) -> Directory {
    let maps = MapDouble::new().with("g1", map);
    let voucher = MapKeyId::new("g1").unwrap();
    let mut dir = Directory::new();
    for statement in certs {
        let cert = Cert::issue(statement, voucher.clone(), map).unwrap();
        dir.add_cert(&maps, at(1), cert).unwrap();
    }
    for (role, key, from) in revocations {
        let rev =
            SignerRevocation::issue(role, key.key_id(), at(from), voucher.clone(), map).unwrap();
        dir.add_revocation(&maps, at(1), rev).unwrap();
    }
    dir
}

/// SplitMix64: a seeded generator, so every property test names its seed in its failure message.
pub(super) struct Rng(pub(super) u64);

impl Rng {
    pub(super) fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..n`.
    pub(super) fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    /// A number in `lo..=hi`.
    pub(super) fn between(&mut self, lo: u32, hi: u32) -> u32 {
        lo + u32::try_from(self.below(u64::from(hi - lo) + 1)).unwrap()
    }

    pub(super) fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}
