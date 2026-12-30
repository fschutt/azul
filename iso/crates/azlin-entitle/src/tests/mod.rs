//! The tests of azlin-entitle: checks N1 to N24 of the lane brief (`W1-S13a.md` section 6), each named with its number.
//! Every test enters through the public API (`Ledger`, `daily_pass`, `sign`, `Outbox`, `hand_over`), never a private
//! helper: this module uses only what `lib.rs` exports.
//!
//! The doubles are here: [`window`] and [`anchors`] make the payments keys of a signed map, [`Rng`] is the seeded
//! generator of the property tests, and `book()` is a plan table with five tiers. The registry double and the fault
//! model of the simulation are `crate::sim`.

use azlin_creds::{SeedSigner, Signer};
use azlin_keys::{Entropy, EntropyError};
use azlin_proto::units::{ByteSize, Days, UnixSecs};
use azlin_regbase::{
    AccountKind, AnchorSet, EntitlementState, Features, KeyWindow, RegionId, RegionSet, SmallText,
};

use crate::{
    AccountId, AccountState, Day, Event, EventId, Ledger, MemStore, PlanFacts, PlanTable, Rest,
    ServiceTime, Source, SourceKind, TierId,
};

mod crash_tests;
mod daily_tests;
mod gift_tests;
mod ledger_tests;
mod model_tests;
mod outbox_tests;
mod shape_tests;
mod sign_tests;
mod sim_tests;
mod store_tests;
mod types_tests;

pub(crate) fn day(n: u32) -> Day {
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

/// `PeriodGranted` of `days` days in tier `t` for account `a`, once-only id `id`, from the operator, who may let each day
/// stay a day in another plan.
pub(super) fn grant(a: u8, t: &str, days: u32, id: u64) -> Event {
    Event::PeriodGranted {
        account: acct(a),
        tier: tier(t),
        days: Days::new(days),
        rest: Rest::DayForDay,
        source: Source {
            id: eid(id),
            kind: SourceKind::Operator,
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

pub(super) fn features(names: &[&str]) -> Features {
    Features::new(names.iter().map(|n| SmallText::new(n).unwrap()).collect()).unwrap()
}

pub(super) fn regions(numbers: &[u16]) -> RegionSet {
    RegionSet::new(numbers.iter().map(|n| RegionId::new(*n)).collect()).unwrap()
}

pub(crate) fn plan(
    kind: AccountKind,
    seats: u32,
    quota_gb: u64,
    retention_days: u32,
    names: &[&str],
    numbers: &[u16],
) -> PlanFacts {
    PlanFacts {
        kind,
        seats,
        quota: ByteSize::gb(quota_gb),
        retention: Days::new(retention_days),
        features: features(names),
        regions_allowed: regions(numbers),
    }
}

/// Five tiers: two personal, a family, a team and a business plan.
pub(super) fn book() -> PlanTable {
    let mut table = PlanTable::new();
    let all = [
        ("P1", plan(AccountKind::Personal, 1, 1_000, 30, &[], &[1])),
        (
            "P2",
            plan(AccountKind::Personal, 1, 2_000, 30, &[], &[1, 2]),
        ),
        (
            "F2",
            plan(AccountKind::Family, 5, 2_000, 60, &["team"], &[1, 2]),
        ),
        (
            "T5",
            plan(
                AccountKind::Team,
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
                AccountKind::Business,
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
pub(crate) struct Drawn(Rng);

impl Entropy for Drawn {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for chunk in out.chunks_mut(8) {
            chunk.copy_from_slice(&self.0.next_u64().to_le_bytes()[..chunk.len()]);
        }
        Ok(())
    }
}

/// The random source with this seed.
pub(crate) fn random(seed: u64) -> Drawn {
    Drawn(Rng(seed))
}

/// The signer of key number `n`: the same key each time, another one for another number.
pub(crate) fn signer(n: u8) -> SeedSigner {
    SeedSigner::generate(&mut random(u64::from(n))).unwrap()
}

/// The key of `signer`, trusted from the first second of day `from` until the first second of day `until`.
pub(super) fn window(signer: &SeedSigner, from: u32, until: Option<u32>) -> KeyWindow {
    KeyWindow {
        public: signer.public(),
        not_before: day(from).start().start(),
        not_after: until.map(|n| day(n).start().start()),
        revoked_from: None,
    }
}

/// The keys of a map with these payments keys and no other key.
pub(super) fn anchors(payments: Vec<KeyWindow>) -> AnchorSet {
    AnchorSet {
        payments,
        ..AnchorSet::empty()
    }
}

/// SplitMix64: a seeded generator, so every property test names its seed in its failure message.
pub(crate) struct Rng(pub(crate) u64);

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
