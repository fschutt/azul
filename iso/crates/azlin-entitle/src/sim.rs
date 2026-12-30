//! A registry double, a fault model and a rig that runs the whole service in memory (tests only: N14 to N17, N23).
//!
//! The REGISTRY double applies what S9d's `apply_entitlement` does with a signed entitlement (planning/architecture.md
//! 4.1 "the entitlement's version (the higher wins)"): the signature first, then a lower version is `Stale`, the same
//! version with the same bytes is idempotent and the same version with other bytes is a conflict. The FAULT model sits
//! between the outbox and the registry: a request can be dropped before it arrives, applied with its answer lost,
//! delivered twice, or held and delivered later (which reorders it behind newer ones).
//!
//! The simulation issues with [`Fast`] (two SHA-256s where the signature stands), not with a real key: thousands of runs
//! of dozens of submissions would spend their time in signature arithmetic. The real signature and the payments keys of
//! the map are N10 and N11's, and a few runs here use them too ([`RealKey`], [`Registry::with_anchors`]).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use azlin_creds::{verify_entitlement, Canonical, SeedSigner, SignedEntitlement};
use azlin_proto::sha256;
use azlin_proto::units::UnixSecs;
use azlin_regbase::{AnchorSet, LeaderTime, SignatureSet, SignerId};

use crate::tests::{day, random, signer, Drawn, Rng};
use crate::{
    daily_pass, hand_over, settle_fast_forwards, sign, state_at, AccountId, Applied, Day,
    EntitlementDraft, Event, Issued, Issuer, Jitter, Ledger, LedgerError, MemOutbox, MemStore,
    Outbox, OutboxConfig, PageToken, PlanBook, PlanTable, RefusalCode, ServiceTime, SignError,
    Sink, SinkAnswer, SinkError,
};

/// The id of the fast issuer's key.
pub(crate) const FAST_KEY: SignerId = SignerId::from_bytes([0xFA; SignerId::LEN]);

/// The fast "signatures" of some claims: a complete set, made once with a real key, in which two SHA-256s of
/// the bytes stand where the classical signature was (bytes 50 to 113). No verifier accepts it; two inputs give
/// two sets and one input always the same.
fn fast_signature(payload: &[u8]) -> SignatureSet {
    static SET: OnceLock<Vec<u8>> = OnceLock::new();
    let mut set = SET
        .get_or_init(|| {
            let any = EntitlementDraft::of_plan(
                AccountId::from_bytes([0xFA; 16]),
                crate::tests::plan(azlin_regbase::AccountKind::Personal, 1, 1, 1, &[], &[]),
                None,
                state_at(None, day(1)),
                day(1),
                1,
            );
            let real = sign(&any, &signer(0xFA), &mut random(0xFA)).unwrap();
            real.paper().signature().as_bytes().to_vec()
        })
        .clone();
    let first = sha256(payload);
    let second = sha256(&first);
    set[50..82].copy_from_slice(&first);
    set[82..114].copy_from_slice(&second);
    SignatureSet::from_bytes(&set).unwrap()
}

/// The bytes that are signed for `draft`.
pub(crate) fn payload_of(draft: &EntitlementDraft) -> Vec<u8> {
    draft.claims().canonical_bytes().unwrap()
}

/// An [`Issuer`] that is fast: the simulation's. It signs the same draft the same way every time.
pub(crate) struct Fast;

impl Issuer for Fast {
    fn issue(&mut self, draft: &EntitlementDraft) -> Result<Issued, SignError> {
        draft.check()?;
        let set = fast_signature(&payload_of(draft));
        let paper = SignedEntitlement::from_parts(draft.claims(), FAST_KEY, set).unwrap();
        Ok(Issued::of(paper).unwrap())
    }
}

/// An [`Issuer`] with a real key of its own.
pub(crate) struct RealKey {
    signer: SeedSigner,
    random: Drawn,
}

impl RealKey {
    /// The key number `n` of the tests.
    pub(crate) fn number(n: u8) -> RealKey {
        RealKey {
            signer: signer(n),
            random: random(1_000 + u64::from(n)),
        }
    }
}

impl Issuer for RealKey {
    fn issue(&mut self, draft: &EntitlementDraft) -> Result<Issued, SignError> {
        sign(draft, &self.signer, &mut self.random)
    }
}

/// How the registry double checks a signature.
pub(crate) enum Check {
    /// The fast issuer's.
    Fast,
    /// The payments keys of a map, at a time: the real thing.
    Anchors(AnchorSet, LeaderTime),
}

/// What the registry holds for an account: the entitlement's version and bytes, verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) version: u64,
    pub(crate) bytes: Vec<u8>,
}

/// S9d's `apply_entitlement`, as far as the submission goes.
pub(crate) struct Registry {
    check: Check,
    held: BTreeMap<AccountId, Held>,
    /// Whether an entitlement the registry already holds, submitted again, is answered `Stale { current == version }`
    /// (true) or `Applied` (false): S9d's "no changes (idempotent)" does not say which.
    pub(crate) equal_is_stale: bool,
    pub(crate) puts: u64,
}

impl Registry {
    pub(crate) fn fast() -> Registry {
        Registry {
            check: Check::Fast,
            held: BTreeMap::new(),
            equal_is_stale: false,
            puts: 0,
        }
    }

    pub(crate) fn with_anchors(anchors: AnchorSet, now: LeaderTime) -> Registry {
        Registry {
            check: Check::Anchors(anchors, now),
            held: BTreeMap::new(),
            equal_is_stale: false,
            puts: 0,
        }
    }

    fn signature_ok(&self, e: &Issued) -> bool {
        let paper = e.paper();
        match &self.check {
            Check::Fast => {
                *paper.key() == FAST_KEY && fast_signature(paper.payload()) == *paper.signature()
            }
            Check::Anchors(anchors, now) => verify_entitlement(paper, anchors, *now).is_ok(),
        }
    }

    pub(crate) fn put(&mut self, e: &Issued) -> SinkAnswer {
        self.puts += 1;
        if !self.signature_ok(e) {
            return SinkAnswer::Refused(RefusalCode::new("bad_entitlement").unwrap());
        }
        match self.held.get(&e.account()) {
            Some(have) if have.version > e.version() => SinkAnswer::Stale {
                current: have.version,
            },
            Some(have) if have.version == e.version() => {
                if have.bytes != e.paper().payload() {
                    SinkAnswer::Refused(RefusalCode::new("entitlement_conflict").unwrap())
                } else if self.equal_is_stale {
                    SinkAnswer::Stale {
                        current: have.version,
                    }
                } else {
                    SinkAnswer::Applied
                }
            }
            _ => {
                self.held.insert(
                    e.account(),
                    Held {
                        version: e.version(),
                        bytes: e.paper().payload().to_vec(),
                    },
                );
                SinkAnswer::Applied
            }
        }
    }

    pub(crate) fn held(&self, account: &AccountId) -> Option<&Held> {
        self.held.get(account)
    }

    /// Puts a version straight into the registry: a restored database that is ahead of the ledger's, in a test.
    pub(crate) fn plant(&mut self, account: AccountId, held: Held) {
        self.held.insert(account, held);
    }

    pub(crate) fn accounts(&self) -> impl Iterator<Item = &AccountId> {
        self.held.keys()
    }
}

/// The fault rates of the simulated network, in percent of submissions; the rest arrive and are answered.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Faults {
    /// The request never arrives.
    pub(crate) drop: u64,
    /// The request arrives and is applied, the answer is lost.
    pub(crate) lost_ack: u64,
    /// The request arrives twice.
    pub(crate) duplicate: u64,
    /// The request is held and arrives later, behind whatever was sent meanwhile.
    pub(crate) delay: u64,
}

impl Faults {
    pub(crate) const NONE: Faults = Faults {
        drop: 0,
        lost_ack: 0,
        duplicate: 0,
        delay: 0,
    };
    pub(crate) const RANDOM: Faults = Faults {
        drop: 15,
        lost_ack: 15,
        duplicate: 15,
        delay: 20,
    };
}

/// The registry behind a network that drops, duplicates, reorders and delays.
pub(crate) struct SimSink {
    pub(crate) reg: Registry,
    rng: Rng,
    faults: Faults,
    tick: u64,
    delayed: Vec<(u64, Issued)>,
    pub(crate) sent: u64,
}

impl SimSink {
    pub(crate) fn new(reg: Registry, seed: u64, faults: Faults) -> SimSink {
        SimSink {
            reg,
            rng: Rng(seed),
            faults,
            tick: 0,
            delayed: Vec::new(),
            sent: 0,
        }
    }

    /// One tick of the network: held requests whose time has come arrive (their answers go nowhere).
    pub(crate) fn advance(&mut self) {
        self.tick += 1;
        let tick = self.tick;
        let (arrived, waiting): (Vec<_>, Vec<_>) =
            self.delayed.drain(..).partition(|(due, _)| *due <= tick);
        self.delayed = waiting;
        for (_, e) in arrived {
            self.reg.put(&e);
        }
    }

    /// Whether no request is on its way.
    pub(crate) fn idle(&self) -> bool {
        self.delayed.is_empty()
    }
}

impl Sink for SimSink {
    fn put(&mut self, e: &Issued) -> Result<SinkAnswer, SinkError> {
        self.sent += 1;
        let roll = self.rng.below(100);
        let f = self.faults;
        if roll < f.drop {
            return Err(SinkError::Lost);
        }
        if roll < f.drop + f.lost_ack {
            self.reg.put(e);
            return Err(SinkError::Lost);
        }
        if roll < f.drop + f.lost_ack + f.duplicate {
            self.reg.put(e);
            return Ok(self.reg.put(e));
        }
        if roll < f.drop + f.lost_ack + f.duplicate + f.delay {
            let due = self.tick + 1 + self.rng.below(3);
            self.delayed.push((due, e.clone()));
            return Err(SinkError::TimedOut);
        }
        Ok(self.reg.put(e))
    }
}

/// The service's jitter: a seeded generator, 0 to 40 percent.
pub(crate) struct SeededJitter(pub(crate) Rng);

impl Jitter for SeededJitter {
    fn percent(&mut self) -> u8 {
        u8::try_from(self.0.below(41)).unwrap()
    }
}

/// The whole service in memory: a ledger over a store, an outbox over a queue, a simulated network to a registry
/// double. `now` is the service's clock in seconds, `today` the day it hands the ledger.
pub(crate) struct Rig<'b> {
    pub(crate) ledger: Ledger<'b, MemStore, PlanTable>,
    pub(crate) outbox: Outbox<MemOutbox>,
    pub(crate) sink: SimSink,
    pub(crate) jitter: SeededJitter,
    pub(crate) now: i64,
    pub(crate) today: u32,
    pub(crate) pages: usize,
    /// Who signs: the fast issuer unless a test puts one with a real key here.
    pub(crate) issuer: Box<dyn Issuer + 'b>,
    book: &'b PlanTable,
}

/// The most ticks a drain takes before the run is called stuck.
pub(crate) const MAX_TICKS: usize = 20_000;

impl<'b> Rig<'b> {
    pub(crate) fn new(
        book: &'b PlanTable,
        seed: u64,
        reg: Registry,
        faults: Faults,
        config: OutboxConfig,
    ) -> Rig<'b> {
        Rig {
            ledger: Ledger::new(MemStore::new(), book),
            outbox: Outbox::new(MemOutbox::new(), config).unwrap(),
            sink: SimSink::new(reg, seed ^ 0xA5A5, faults),
            jitter: SeededJitter(Rng(seed ^ 0x5A5A)),
            now: 1_000_000,
            today: 1000,
            pages: 0,
            issuer: Box::new(Fast),
            book,
        }
    }

    fn time(&self) -> ServiceTime {
        UnixSecs::new(self.now)
    }

    fn hand(&mut self, draft: &EntitlementDraft) {
        let now = self.time();
        hand_over(
            &mut self.ledger,
            &mut self.outbox,
            &mut *self.issuer,
            now,
            draft,
        )
        .unwrap();
    }

    /// An event arrives: the ledger applies it and the draft, if any, is handed over.
    pub(crate) fn event(&mut self, event: Event) -> Result<Applied, LedgerError> {
        let applied = self.ledger.apply(Day::new(self.today), event)?;
        if let Some(draft) = &applied.draft {
            self.hand(draft);
        }
        Ok(applied)
    }

    /// The daily pass for today, every page, every draft handed over.
    pub(crate) fn pass(&mut self) {
        let mut page = PageToken::START;
        loop {
            let done = daily_pass(&mut self.ledger, Day::new(self.today), page).unwrap();
            for draft in &done.drafts {
                self.hand(draft);
            }
            match done.next {
                Some(next) => page = next,
                None => return,
            }
        }
    }

    /// One minute passes: the network delivers what was held, the outbox submits what is due, the ledger moves its
    /// version where the registry is ahead.
    pub(crate) fn tick(&mut self) {
        self.now += 60;
        self.sink.advance();
        let now = self.time();
        let report = self
            .outbox
            .drain_once(now, 1000, &mut self.sink, &mut self.jitter)
            .unwrap();
        self.pages += report.pages.len();
        let settled = settle_fast_forwards(
            &mut self.ledger,
            &mut self.outbox,
            &mut *self.issuer,
            now,
            Day::new(self.today),
            &report.fast_forward,
        );
        assert!(
            settled.failed.is_empty(),
            "fast-forward failed: {:?}",
            settled.failed
        );
    }

    /// Ticks until the queue is empty and nothing is on the wire; false when it does not within [`MAX_TICKS`].
    pub(crate) fn drain(&mut self) -> bool {
        for _ in 0..MAX_TICKS {
            if self.outbox.is_empty().unwrap() && self.sink.idle() {
                return true;
            }
            self.tick();
        }
        false
    }

    /// The entitlement the ledger's state says is the latest of `account`: version and canonical bytes.
    pub(crate) fn expected(&self, account: &AccountId) -> Option<(u64, Vec<u8>)> {
        let state = self.ledger.state(account).unwrap()?;
        let draft = draft_of(self.book, account, &state)?;
        Some((state.version, payload_of(&draft)))
    }

    /// The latest entitlement of `account` as the service would hold it signed (what `resubmit_since` is fed).
    pub(crate) fn latest_signed(&mut self, account: &AccountId) -> Option<Issued> {
        let state = self.ledger.state(account).unwrap()?;
        let draft = draft_of(self.book, account, &state)?;
        Some(self.issuer.issue(&draft).unwrap())
    }

    /// Every way the registry differs from what the ledger says about the accounts the ledger knows, as sentences.
    pub(crate) fn diverged_from_ledger(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (account, _) in self.ledger.store().iter() {
            let held = self.sink.reg.held(account);
            match (self.expected(account), held) {
                (Some((version, bytes)), Some(have)) => {
                    if have.version != version || have.bytes != bytes {
                        problems.push(format!("{account:?}: the registry holds version {} but the ledger's latest is {version}", have.version));
                    }
                }
                (Some((version, _)), None) => problems.push(format!(
                    "{account:?}: the registry holds nothing, the ledger's latest is {version}"
                )),
                (None, _) => {}
            }
        }
        problems
    }

    /// [`Rig::diverged_from_ledger`], every ledger account without an entitlement for which the registry holds one, and
    /// every account the registry holds that the ledger never heard of: what cannot happen unless a database was
    /// restored under the ledger (a lost entitlement is the provider's event to bring back, not the outbox's).
    pub(crate) fn diverged(&self) -> Vec<String> {
        let mut problems = self.diverged_from_ledger();
        for (account, _) in self.ledger.store().iter() {
            if let (None, Some(have)) = (self.expected(account), self.sink.reg.held(account)) {
                problems.push(format!(
                    "{account:?}: the registry holds version {} for an account with no entitlement",
                    have.version
                ));
            }
        }
        for account in self.sink.reg.accounts() {
            if self.ledger.state(account).unwrap().is_none() {
                problems.push(format!(
                    "{account:?}: the registry holds an account the ledger never heard of"
                ));
            }
        }
        problems
    }
}

/// The draft the stored state of `account` stands for: the one that was issued at its version (none for an account
/// without an entitlement). The plan comes from the book, the issue day is the stored one.
pub(crate) fn draft_of(
    book: &PlanTable,
    account: &AccountId,
    state: &crate::AccountState,
) -> Option<EntitlementDraft> {
    let tier = state.tier.as_ref()?;
    let issued = state.last_issued?;
    let plan = book.plan(tier).unwrap();
    Some(EntitlementDraft::of_plan(
        *account,
        plan,
        state.period_until,
        state_at(state.period_until, issued),
        issued,
        state.version,
    ))
}
