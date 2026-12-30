//! From the signature of the payments service to the quota of the account, with the real registry; and the prices.

use azlin_creds::{sign_entitlement, SeedSigner, Signer};
use azlin_keys::{Entropy, EntropyError, Secret, Span};
use azlin_proto::contract4::native::Status;
use azlin_regbase::{
    AccountKind, DayStart, EntitlementState, Features, KeyWindow, LogIndex, MetaGroupId, RegionSet,
};
use azlin_registry::account::{apply_entitlement, files, Files, PolicyDefaults};
use azlin_registry::testkit::{from_map, Fixture};
use azlin_registry::{
    AccountPolicy, AccountRow, ApplyCtx, Change, MemRegistry, RegistryRead, RegistryStore,
};
use azlin_seams::ByteCount;

use super::super::reply::tell;
use super::super::test_bed::*;
use super::*;

const GB: u64 = 1_000_000_000;
const TODAY: LeaderTime = LeaderTime::from_secs(NOW);

/// Random bytes that are the same in every run.
struct Counts(u8);

impl Entropy for Counts {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for byte in out {
            self.0 = self.0.wrapping_mul(5).wrapping_add(1);
            *byte = self.0;
        }
        Ok(())
    }
}

fn key(seed: u8) -> SeedSigner {
    SeedSigner::generate(&mut Counts(seed)).unwrap()
}

fn trusted(key: &SeedSigner) -> KeyWindow {
    KeyWindow {
        public: key.public(),
        not_before: LeaderTime::from_secs(0),
        not_after: None,
        revoked_from: None,
    }
}

/// Alice's plan with this number and this many GB, paid for the next thirty days.
fn plan(version: u64, gb: u64) -> EntitlementClaims {
    EntitlementClaims {
        whom: EntitlementFor::Account(ALICE),
        kind: AccountKind::Personal,
        seats: 1,
        quota: ByteCount::new(gb * GB),
        retention: Span::days(30),
        features: Features::empty(),
        period_until: DayStart::of(TODAY).plus_days(Span::days(30)),
        state: EntitlementState::Active,
        regions_allowed: RegionSet::empty(),
        issued_at: DayStart::of(TODAY),
        version,
    }
}

fn signed(by: &SeedSigner, claims: EntitlementClaims) -> Vec<u8> {
    sign_entitlement(by, claims, &mut Counts(9))
        .unwrap()
        .encode()
        .unwrap()
}

/// The policy of a new account.
struct Policies;

impl PolicyDefaults for Policies {
    fn policy_for(&self, kind: AccountKind) -> AccountPolicy {
        let fixture = Fixture::new();
        fixture.account_row(fixture.account, kind).policy
    }
}

/// A registry that knows one payments key and one key of the operator.
struct Group {
    registry: MemRegistry,
    entries: u64,
}

impl Group {
    fn new(payments: KeyWindow, operator: KeyWindow) -> Group {
        let mut registry = MemRegistry::new();
        let anchors = AnchorSet {
            payments: vec![payments],
            operator: vec![operator],
            from: from_map(1),
            ..AnchorSet::empty()
        };
        registry.commit(&[Change::PutAnchors(anchors)]).unwrap();
        Group {
            registry,
            entries: 0,
        }
    }

    /// Somebody brings these bytes, and the group applies the order.
    fn put(&mut self, body: Vec<u8>) -> Result<Taken, Refused> {
        let brought = Brought::read(body)?;
        self.entries += 1;
        let ctx = ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(self.entries), TODAY);
        let order = TakeThis {
            account: brought.account,
            signed: brought.signed,
        };
        let applied =
            apply_entitlement(&self.registry, &Entitlements, &Policies, &ctx, &order).unwrap();
        self.registry.commit(&applied.changes).unwrap();
        taken(&applied.reply)
    }

    fn alice(&self) -> AccountRow {
        self.registry.account(&ALICE).unwrap().unwrap()
    }
}

/// RED when what was paid for does not become the quota, or when an old entitlement takes the place of a new one.
#[test]
fn what_somebody_paid_for_is_the_quota_of_the_account() {
    let pay = key(1);
    let mut group = Group::new(trusted(&pay), trusted(&key(2)));
    let first = signed(&pay, plan(1, 1_000));
    assert_eq!(group.put(first.clone()), Ok(Taken::Now));
    assert_eq!(group.alice().quota, ByteCount::new(1_000 * GB));
    // the payments service heard no answer and brings it again
    assert_eq!(group.put(first.clone()), Ok(Taken::Already));
    // Alice pays for more
    assert_eq!(group.put(signed(&pay, plan(3, 2_000))), Ok(Taken::Now));
    assert_eq!(group.alice().quota, ByteCount::new(2_000 * GB));
    // the first one comes late
    assert_eq!(group.put(first), Ok(Taken::Older { newest: 3 }));
    // another one with the number that is there already
    assert_eq!(
        group.put(signed(&pay, plan(3, 9_000))),
        Ok(Taken::AnotherWithThisNumber)
    );
    assert_eq!(group.alice().quota, ByteCount::new(2_000 * GB));
}

/// RED when an account takes files after it went to a plan that is smaller than what it holds.
#[test]
fn a_plan_that_is_smaller_than_what_she_holds_stops_the_files_in_the_same_step() {
    let pay = key(1);
    let mut group = Group::new(trusted(&pay), trusted(&key(2)));
    group.put(signed(&pay, plan(1, 1_000))).unwrap();
    let holds = ByteCount::new(400 * GB);
    group.registry.store_bytes(ALICE, holds);
    assert_eq!(
        files(&group.alice(), holds),
        Files::Fit(ByteCount::new(600 * GB))
    );
    assert_eq!(group.put(signed(&pay, plan(2, 100))), Ok(Taken::Now));
    let after = group.alice();
    assert_eq!(files(&after, holds), Files::Stopped { held: holds });
    // that is what she may still write her deletes above
    assert_eq!(after.held, Some(holds));
}

/// RED when a key that is none of the payments service gives storage away.
#[test]
fn only_a_payments_key_that_still_counts_gives_storage() {
    let (pay, operator) = (key(1), key(2));
    let mut group = Group::new(trusted(&pay), trusted(&operator));
    for by in [&operator, &key(3)] {
        assert_eq!(
            group.put(signed(by, plan(1, 1_000))),
            Err(Refused::NotProven)
        );
    }
    // one changed byte of the signature
    let mut changed = signed(&pay, plan(1, 1_000));
    let last = changed.len() - 1;
    changed[last] ^= 1;
    assert_eq!(group.put(changed), Err(Refused::NotProven));
    // stolen today
    let revoked = KeyWindow {
        revoked_from: Some(DayStart::of(TODAY).start()),
        ..trusted(&pay)
    };
    let mut group = Group::new(revoked, trusted(&operator));
    assert_eq!(
        group.put(signed(&pay, plan(1, 1_000))),
        Err(Refused::NotProven)
    );
    assert_eq!(group.registry.account(&ALICE), Ok(None));
}

/// RED when an invitation, which is for one person, can be made out to an account by whoever brings it.
#[test]
fn only_an_entitlement_of_an_account_is_taken() {
    let pay = key(1);
    let mut group = Group::new(trusted(&pay), trusted(&key(2)));
    let invitation = EntitlementClaims {
        whom: EntitlementFor::who_shows(&Secret::from_bytes([7; 32])),
        ..plan(1, 1_000)
    };
    let tomorrow = EntitlementClaims {
        issued_at: DayStart::of(TODAY).plus_days(Span::days(2)).unwrap(),
        ..plan(1, 1_000)
    };
    let whole = signed(&pay, plan(1, 1_000));
    let cut = whole[..whole.len() - 1].to_vec();
    let longer = [whole, vec![0]].concat();
    for body in [
        signed(&pay, invitation),
        signed(&pay, tomorrow),
        signed(&pay, plan(0, 1_000)),
        cut,
        longer,
        Vec::new(),
        b"1000 GB, please".to_vec(),
    ] {
        assert_eq!(group.put(body), Err(no_entitlement()));
    }
    assert_eq!(group.registry.account(&ALICE), Ok(None));
}

/// What a stranger hears when he asks for the prices.
async fn asked(prices: Read<Arc<Prices>>) -> Got {
    let bed = Bed::new();
    let mut got = Got::default();
    let free = super::super::allowed::Free::new(Arc::clone(&bed.desk));
    tell(&free, price_list(prices), &mut got).await.unwrap();
    got
}

/// RED when a server that could not read the prices says that there are none: an app would show "free".
#[tokio::test]
async fn prices_that_were_not_read_are_not_no_prices() {
    for prices in [Read::NotThere, Read::NotKnown(azlin_known::Why::NoAnswer)] {
        let got = asked(prices).await;
        assert_eq!(got.status(), Status::RetryAfter);
    }
    let none = Prices {
        sign_up: SignUp::Invited,
        list: Listed::NotSigned,
    };
    let got = asked(Read::Known(Arc::new(none))).await;
    let told = got.done::<PriceListAnswer>();
    assert_eq!(
        (told.sign_up, told.list),
        (SignUp::Invited, PriceTable::None)
    );
    assert!(got.body.is_empty());

    let number = PricesNumber::new(7).unwrap();
    let bytes = Bytes::from_static(b"what the operator signed");
    let list = Listed::Signed {
        number,
        bytes: bytes.clone(),
    };
    let sign_up = SignUp::Paid;
    let got = asked(Read::Known(Arc::new(Prices { sign_up, list }))).await;
    let told = got.done::<PriceListAnswer>();
    assert_eq!(told.list, PriceTable::Signed { number });
    assert_eq!(got.body, bytes);
}
