//! From the signature of the payments service to the quota of the account, with the real registry; and the prices.

use azlin_creds::{sign_entitlement, SeedSigner, Signer};
use azlin_keys::{Entropy, EntropyError, Secret, Span};
use azlin_proto::contract4::native::Status;
use azlin_regbase::{AccountKind, DayStart, EntitlementState, Features, KeyWindow, RegionSet};
use azlin_registry::account::{files, AccountReply, Files};
use azlin_registry::testkit::{from_map, Fixture};
use azlin_registry::{AccountPolicy, AccountRow, Change, MemRegistry, RegistryStore, Sure};
use azlin_seams::ByteCount;
use azlin_wire::refuse::{Forbidden, WhyForbidden};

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

/// The secret in the link that the operator sends.
fn link() -> Secret<32> {
    Secret::from_bytes([7; 32])
}

/// A plan for whoever shows this secret first.
fn invitation(secret: &Secret<32>, gb: u64) -> EntitlementClaims {
    EntitlementClaims {
        whom: EntitlementFor::who_shows(secret),
        ..plan(1, gb)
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

/// A registry that knows one payments key and the identity key of one metadata group.
struct Group {
    registry: MemRegistry,
    entries: u64,
}

impl Group {
    fn new(payments: KeyWindow, identity: KeyWindow) -> Group {
        let mut registry = MemRegistry::new();
        let anchors = AnchorSet {
            payments: vec![payments],
            identity: vec![(MetaGroupId::FIRST, identity)],
            from: from_map(1),
        };
        registry.commit(&[Change::PutAnchors(anchors)]).unwrap();
        Group {
            registry,
            entries: 0,
        }
    }

    /// Somebody brings these bytes to a server of the group.
    fn put(&mut self, body: Vec<u8>) -> Result<Taken, Refused> {
        let brought = Brought::read(body)?;
        brought.check(&self.registry.anchors().unwrap(), TODAY)?;
        match self.here(&brought) {
            Here::ChangesNothing(said) => said,
            Here::NeedsTheGroup => self.apply(brought),
        }
    }

    fn here(&self, brought: &Brought) -> Here {
        let here = brought.here(&self.registry, &Entitlements, &Policies, TODAY);
        here.expect("the rows can be read")
    }

    /// The same, when that server has old keys and lets everything through.
    fn put_unseen(&mut self, body: Vec<u8>) -> Result<Taken, Refused> {
        self.apply(Brought::read(body)?)
    }

    /// The group applies the order of a server.
    fn apply(&mut self, brought: Brought) -> Result<Taken, Refused> {
        self.entries += 1;
        let ctx = ApplyCtx::new(
            MetaGroupId::FIRST,
            LogIndex::new(self.entries),
            TODAY,
            Sure::Agreed,
        );
        let Brought { whom, signed, .. } = brought;
        let (changes, reply) = match whom {
            EntitlementFor::Account(account) => {
                let order = TakeThis { account, signed };
                let applied =
                    apply_entitlement(&self.registry, &Entitlements, &Policies, &ctx, &order)
                        .unwrap();
                (applied.changes, taken(&applied.reply))
            }
            EntitlementFor::FirstWhoShows(secret_hash) => {
                let order = InvitationPut {
                    secret_hash,
                    signed,
                };
                let applied =
                    apply_invitation(&self.registry, &Entitlements, &ctx, &order).unwrap();
                (applied.changes, written_down(applied.reply))
            }
        };
        self.registry.commit(&changes).unwrap();
        reply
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

/// RED when a key that is none of the payments service gives storage away, also when the server in front has old keys.
#[test]
fn only_a_payments_key_that_still_counts_gives_storage() {
    let (pay, of_the_group) = (key(1), key(2));
    // one changed byte of the signature
    let mut changed = signed(&pay, plan(1, 1_000));
    let last = changed.len() - 1;
    changed[last] ^= 1;
    let stolen_today = KeyWindow {
        revoked_from: Some(DayStart::of(TODAY).start()),
        ..trusted(&pay)
    };
    let guest = invitation(&link(), 1_000);
    for (what, key_now, body) in [
        (
            "the key of the metadata group",
            trusted(&pay),
            signed(&of_the_group, plan(1, 1_000)),
        ),
        (
            "nobody's key",
            trusted(&pay),
            signed(&key(3), plan(1, 1_000)),
        ),
        (
            "an invitation by nobody's key",
            trusted(&pay),
            signed(&key(3), guest.clone()),
        ),
        ("a changed byte", trusted(&pay), changed),
        (
            "a stolen key",
            stolen_today.clone(),
            signed(&pay, plan(1, 1_000)),
        ),
        (
            "an invitation by a stolen key",
            stolen_today,
            signed(&pay, guest),
        ),
    ] {
        for put in [Group::put, Group::put_unseen] {
            let mut group = Group::new(key_now.clone(), trusted(&of_the_group));
            assert_eq!(
                put(&mut group, body.clone()),
                Err(Refused::NotProven),
                "{what}"
            );
            assert_eq!(group.registry.account(&ALICE), Ok(None), "{what}");
        }
    }
}

/// RED when somebody without an account can keep the metadata group busy with papers that he wrote himself.
#[tokio::test]
async fn a_stranger_with_a_forged_paper_costs_the_group_nothing() {
    let mut group = Group::new(trusted(&key(1)), trusted(&key(2)));
    let forged = [
        signed(&key(3), plan(1, 1_000)),
        signed(&key(3), invitation(&link(), 1_000)),
        b"1000 GB, please".to_vec(),
    ];
    for body in &forged {
        assert!(group.put(body.clone()).is_err());
    }
    assert_eq!(group.entries, 0);
    // the good one needs an entry, whoever brings it
    group.put(signed(&key(1), plan(1, 1_000))).unwrap();
    assert_eq!(group.entries, 1);

    // the same over a connection on which nobody has said who he is
    let bed = Bed::new();
    let (guest, _) = bed.stranger();
    let why = WhyForbidden::NotProven;
    for body in &forged[..2] {
        let got = bed.ask(&guest, EntitlementPut {}, body).await;
        assert_eq!(got.refused(), Forbidden { why }.into());
    }
    assert!(bed.desk.entries().is_empty(), "{:?}", bed.desk.entries());
}

/// RED when a customer can fill the log of the metadata group with her own good entitlement, or when the server in front says
/// something else than the group would.
#[tokio::test]
async fn a_paper_that_changes_nothing_costs_the_group_nothing() {
    let pay = key(1);
    let mut group = Group::new(trusted(&pay), trusted(&key(2)));
    let first = signed(&pay, plan(1, 1_000));
    let family = EntitlementClaims {
        kind: AccountKind::Family,
        ..plan(3, 1_000)
    };
    let newest = signed(&pay, family);
    let guest = signed(&pay, invitation(&link(), 1_000));
    for new in [&first, &newest, &guest] {
        assert_eq!(group.put(new.clone()), Ok(Taken::Now));
    }
    assert_eq!(group.entries, 3);
    let changes_nothing = [
        (first.clone(), Ok(Taken::Older { newest: 3 })),
        (newest.clone(), Ok(Taken::Already)),
        (guest.clone(), Ok(Taken::Already)),
        (
            signed(&pay, plan(3, 9_000)),
            Ok(Taken::AnotherWithThisNumber),
        ),
        (
            signed(&pay, invitation(&link(), 9_000)),
            Ok(Taken::AnotherWithThisNumber),
        ),
        // a family does not become a person
        (
            signed(&pay, plan(4, 1_000)),
            Ok(Taken::Never(WhyNever::SmallerKind)),
        ),
    ];
    for (body, said) in &changes_nothing {
        assert_eq!(group.put(body.clone()), *said);
        assert_eq!(group.entries, 3);
    }
    for (body, said) in &changes_nothing {
        assert_eq!(group.put_unseen(body.clone()), *said);
    }

    // the same over a connection
    let bed = Bed::new();
    let alice = group.alice();
    bed.desk.around().registry = group.registry;
    let (visitor, _) = bed.stranger();
    for (body, said) in [
        (&newest, EntitlementTaken::Already),
        (
            &first,
            EntitlementTaken::Older {
                newest: EntitlementNumber::new(3).unwrap(),
            },
        ),
    ] {
        let got = bed.ask(&visitor, EntitlementPut {}, body).await;
        assert_eq!(got.done::<EntitlementPutAnswer>().outcome, said);
    }
    assert!(bed.desk.around().orders.is_empty());
    // a newer one is an order
    let said = AccountReply::of(&alice, AccountWrite::Updated);
    let said = Answer::Account(AccountOutcome::Done(said));
    bed.desk.around().replies.push_back(said);
    let number = EntitlementNumber::new(4).unwrap();
    let next = EntitlementClaims {
        kind: AccountKind::Family,
        ..plan(4, 2_000)
    };
    let got = bed
        .ask(&visitor, EntitlementPut {}, &signed(&pay, next))
        .await;
    let answer = got.done::<EntitlementPutAnswer>();
    assert_eq!(answer.outcome, EntitlementTaken::Now { number });
    assert_eq!(bed.desk.around().orders.len(), 1);
}

/// RED when a paper of tomorrow, a paper with another byte or a piece of one becomes a plan.
#[test]
fn only_a_whole_entitlement_of_today_is_taken() {
    let pay = key(1);
    let mut group = Group::new(trusted(&pay), trusted(&key(2)));
    let tomorrow = EntitlementClaims {
        issued_at: DayStart::of(TODAY).plus_days(Span::days(2)).unwrap(),
        ..plan(1, 1_000)
    };
    let whole = signed(&pay, plan(1, 1_000));
    let cut = whole[..whole.len() - 1].to_vec();
    let longer = [whole, vec![0]].concat();
    for body in [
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
    assert_eq!(group.entries, 0);
}

/// RED when an invitation is written down twice, when a second one takes its place, or when one opens an account before
/// anybody has shown the secret.
#[test]
fn an_invitation_waits_in_the_registry_for_its_secret() {
    let pay = key(1);
    let mut group = Group::new(trusted(&pay), trusted(&key(2)));
    let first = signed(&pay, invitation(&link(), 1_000));
    assert_eq!(group.put(first.clone()), Ok(Taken::Now));
    let EntitlementFor::FirstWhoShows(hash) = EntitlementFor::who_shows(&link()) else {
        panic!("it is for whoever shows the secret");
    };
    let row = group.registry.invitation(&hash).unwrap().unwrap();
    assert_eq!((row.used_by, row.signed.as_bytes()), (None, &first[..]));
    assert_eq!(group.registry.account(&ALICE), Ok(None));
    // the operator heard no answer and brings it again
    assert_eq!(group.put(first), Ok(Taken::Already));
    // a bigger plan with the same secret
    assert_eq!(
        group.put(signed(&pay, invitation(&link(), 9_000))),
        Ok(Taken::AnotherWithThisNumber)
    );
}

/// RED when a letter that somebody finds after years still opens an account.
#[test]
fn an_invitation_ends_with_its_last_day() {
    let pay = key(1);
    let today = DayStart::of(TODAY);
    for (last_day, wanted) in [
        (Some(today), Ok(Taken::Never(WhyNever::Over))),
        (today.plus_days(Span::days(1)), Ok(Taken::Now)),
    ] {
        for put in [Group::put, Group::put_unseen] {
            let mut group = Group::new(trusted(&pay), trusted(&key(2)));
            let claims = EntitlementClaims {
                period_until: last_day,
                ..invitation(&link(), 1_000)
            };
            assert_eq!(put(&mut group, signed(&pay, claims)), wanted);
        }
    }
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
