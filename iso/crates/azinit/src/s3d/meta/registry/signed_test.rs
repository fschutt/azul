//! From a text that a map key signed to the row in the registry, with real signatures.

use std::num::NonZeroU64;

use azlin_creds::{sign_entitlement, EntitlementClaims, EntitlementFor, SeedSigner, Signer};
use azlin_keys::{Entropy, EntropyError, Span};
use azlin_links::PublicLinkId;
use azlin_oprows::Said;
use azlin_proto::placement::fixture::{issuer, map_key, map_key_of, root, root_of, vouched};
use azlin_proto::placement::sign::{key_trust, KeyRow, MapKey, Use, Uses};
use azlin_proto::units::{AnyClock, UnixSecs};
use azlin_regbase::{
    AccountId, AccountKind, AnchorSet, DayStart, EntitlementState, Features, KeyWindow, LogIndex,
    MetaGroupId, RegionSet, SignerId,
};
use azlin_registry::account::{
    apply_key_revocation, apply_operator, AccountOutcome, AccountRefusal, AccountWrite,
    EntitlementError, EntitlementVerifier, KeyRevocationCmd, KeyRevocationOutcome, OperatorRowCmd,
};
use azlin_registry::testkit::{from_map, Fixture};
use azlin_registry::{
    registry_digest, ApplyCtx, Change, MemRegistry, RegistryRead, RegistryStore, Sure,
};
use azlin_seams::ByteCount;

use super::super::super::db::MetaDb;
use super::super::{SqlRegistry, SCHEMA};
use super::*;
use crate::s3d::native::pay::Entitlements;

const MONDAY: u64 = 1_800_057_600;
const HOUR: u64 = 3_600;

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

fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(MONDAY + seconds)
}

fn ctx(index: u64) -> ApplyCtx {
    ApplyCtx::new(
        MetaGroupId::FIRST,
        LogIndex::new(index),
        at(12 * HOUR),
        Sure::Agreed,
    )
}

fn bytes(text: &str) -> SignedBytes {
    SignedBytes::from_slice(text.as_bytes()).unwrap()
}

fn row() -> KeyRow {
    vouched(&map_key(0), 0)
}

fn trust() -> MapTrust {
    key_trust(Some(&issuer()), &[row()], &[])
}

fn order(account: AccountId, number: u64, does: Does, by: &MapKey) -> SignedBytes {
    let said = Said {
        account,
        number: NonZeroU64::new(number).unwrap(),
        day: DayStart::of(at(0)),
        does,
    };
    bytes(&AccountOrder::issue(said, by).unwrap().to_text())
}

fn ends(role: Role, key: SignerId, from: LeaderTime, by: &MapKey) -> SignedBytes {
    let from: UnixSecs<AnyClock> = UnixSecs::new(seconds(from));
    bytes(
        &SignerRevocation::issue(role, key, from, by)
            .unwrap()
            .to_text(),
    )
}

fn account_said(signed: &SignedBytes, trust: &MapTrust) -> Result<OperatorFacts, OperatorError> {
    OperatorVerifier::verify(&SignedByTheOperator, signed, trust, at(HOUR))
}

fn key_said(signed: &SignedBytes, trust: &MapTrust) -> Result<KeyRevocationFacts, OperatorError> {
    KeyRevocationVerifier::verify(&SignedByTheOperator, signed, trust, at(HOUR))
}

const ANNA: AccountId = AccountId::from_bytes([1; 16]);

#[test]
fn each_order_of_the_operator_reaches_the_registry() {
    let day = DayStart::of(at(0));
    let link = PublicLinkId::from_bytes([1; 8]).unwrap();
    let orders = [
        (Does::Lock, OperatorAction::Lock),
        (Does::Unlock, OperatorAction::Unlock),
        (Does::Ban { until: day }, OperatorAction::Ban { until: day }),
        (Does::Unban, OperatorAction::Unban),
        (Does::Close, OperatorAction::Door(AccountDoor::Closed)),
        (Does::Reopen, OperatorAction::Door(AccountDoor::Open)),
        (Does::LinksOff, OperatorAction::LinksDisabled(true)),
        (Does::LinksOn, OperatorAction::LinksDisabled(false)),
        (
            Does::BlockLink { link },
            OperatorAction::Link {
                link,
                is: LinkBlock::Blocked,
            },
        ),
        (
            Does::UnblockLink { link },
            OperatorAction::Link {
                link,
                is: LinkBlock::NotBlocked,
            },
        ),
        (Does::Archive, OperatorAction::ArchiveMark),
        (Does::Unarchive, OperatorAction::ArchiveRelease),
        (Does::EraseAgain { day }, OperatorAction::EraseAgain { day }),
    ];
    for (number, (does, action)) in (1..).zip(orders) {
        let facts = OperatorFacts {
            account: ANNA,
            action,
            seq: number,
            signed_at: day,
        };
        let signed = order(ANNA, number, does, &map_key(0));
        assert_eq!(account_said(&signed, &trust()), Ok(facts), "{does}");
    }
}

/// What reaches a server without the signature of a key that may sign orders. RED when one of them counts.
#[test]
fn no_text_counts_that_the_operator_did_not_sign() {
    let key = SignerId::from_bytes([0xab; SignerId::LEN]);
    let good = order(ANNA, 1, Does::Lock, &map_key(0));
    let word = ends(Role::Payments, key, at(0), &map_key(0));

    // a key of another root
    let his = map_key_of(&root_of(9), 0, 9);
    let unknown: Result<OperatorFacts, OperatorError> = Err(OperatorError::UnknownKey);
    let forged = order(ANNA, 1, Does::Lock, &his);
    assert_eq!(account_said(&forged, &trust()), unknown);
    let forged = ends(Role::Payments, key, at(0), &his);
    assert_eq!(key_said(&forged, &trust()).err(), unknown.err());

    // the registry has taken no map yet
    let nobody = MapTrust::default();
    assert_eq!(account_said(&good, &nobody), unknown);
    assert_eq!(key_said(&word, &nobody).err(), unknown.err());

    // a key that the root lets sign maps only
    let maps_only = root().vouch(&map_key(0), Uses::of(&[Use::Map]), 0, 0);
    let maps_only = key_trust(Some(&issuer()), &[maps_only.unwrap()], &[]);
    assert_eq!(account_said(&good, &maps_only), unknown);
    assert_eq!(key_said(&word, &maps_only).err(), unknown.err());

    // another account under the same signature
    let text = std::str::from_utf8(good.as_bytes()).unwrap();
    let changed = text.replace(&ANNA.to_string(), &"02".repeat(16));
    assert_ne!(changed, text);
    let bad = Err(OperatorError::BadSignature);
    assert_eq!(account_said(&bytes(&changed), &trust()), bad);

    // one kind of paper in the place of the other, and bytes that are no text
    let no_order: Result<OperatorFacts, OperatorError> = Err(OperatorError::Malformed);
    assert_eq!(account_said(&word, &trust()), no_order);
    assert_eq!(key_said(&good, &trust()).err(), no_order.err());
    let noise = SignedBytes::from_slice(&[0xff; 90]).unwrap();
    assert_eq!(account_said(&noise, &trust()), no_order);
    assert_eq!(key_said(&noise, &trust()).err(), no_order.err());
}

/// The plan that a key signed at this time.
fn paper(by: &SeedSigner, account: AccountId, issued: LeaderTime) -> SignedBytes {
    let claims = EntitlementClaims {
        whom: EntitlementFor::Account(account),
        kind: AccountKind::Personal,
        seats: 1,
        quota: ByteCount::new(100_000_000_000_000),
        retention: Span::days(30),
        features: Features::empty(),
        period_until: DayStart::of(issued).plus_days(Span::days(30)),
        state: EntitlementState::Active,
        regions_allowed: RegionSet::empty(),
        issued_at: DayStart::of(issued),
        version: 9,
    };
    let paper = sign_entitlement(by, claims, &mut Counts(9)).unwrap();
    SignedBytes::new(paper.encode().unwrap()).unwrap()
}

/// A registry that has taken a map with one payments key, and has Anna's account.
fn rows(payments: &SeedSigner, account: AccountId) -> Vec<Change> {
    let anchors = AnchorSet {
        payments: vec![KeyWindow {
            public: payments.public(),
            not_before: LeaderTime::from_secs(0),
            not_after: None,
            revoked_from: None,
        }],
        from: from_map(1),
        ..AnchorSet::empty()
    };
    let anna = Fixture::new().account_row(account, AccountKind::Personal);
    vec![
        Change::PutIssuer(issuer()),
        Change::AddMapKey(row()),
        Change::PutAnchors(anchors),
        Change::PutAccount(anna),
    ]
}

/// The word of the operator is an entry like every other one: each server of the group checks it by its own rows.
fn hears<R: RegistryStore>(registry: &mut R, word: &SignedBytes) -> KeyRevocationOutcome {
    let order = KeyRevocationCmd {
        signed: word.clone(),
    };
    let done = apply_key_revocation(&*registry, &SignedByTheOperator, &ctx(1), &order).unwrap();
    registry.commit(&done.changes).unwrap();
    done.reply
}

/// The payments key was stolen on Monday morning, and on Monday noon the thief signs 100 TB for himself.
#[test]
fn a_revoked_payments_key_gives_no_storage_on_any_server() {
    let payments = SeedSigner::generate(&mut Counts(3)).unwrap();
    let paid = paper(&payments, ANNA, at(0));
    let word = ends(Role::Payments, payments.public().id(), at(0), &map_key(0));
    let his = map_key_of(&root_of(9), 0, 9);
    let forged = ends(Role::Payments, payments.public().id(), at(0), &his);

    let db = MetaDb::open_memory().unwrap();
    db.conn.execute_batch(SCHEMA).unwrap();
    let mut on_disk = SqlRegistry::new(&db.conn);
    let mut in_memory = MemRegistry::new();
    on_disk.commit(&rows(&payments, ANNA)).unwrap();
    in_memory.commit(&rows(&payments, ANNA)).unwrap();

    let counts = |registry: &dyn RegistryRead| {
        let anchors = registry.anchors().unwrap();
        Entitlements.verify(&paid, &ANNA, &anchors, at(12 * HOUR))
    };
    assert!(counts(&on_disk).is_ok() && counts(&in_memory).is_ok());

    // somebody else's word ends no key
    let refused = KeyRevocationOutcome::Refused(AccountRefusal::BadOperatorRow);
    assert_eq!(hears(&mut on_disk, &forged), refused);
    assert_eq!(hears(&mut in_memory, &forged), refused);
    assert!(counts(&on_disk).is_ok() && counts(&in_memory).is_ok());

    for reply in [hears(&mut on_disk, &word), hears(&mut in_memory, &word)] {
        assert!(matches!(
            reply,
            KeyRevocationOutcome::Done(done) if done.write == AccountWrite::Updated
        ));
    }
    let revoked = Err(EntitlementError::KeyRevoked);
    assert_eq!(counts(&on_disk).map(drop), revoked);
    assert_eq!(counts(&in_memory).map(drop), revoked);
    assert_eq!(registry_digest(&on_disk), registry_digest(&in_memory));
}

/// The operator bans Anna and lets her in again. Somebody sends the ban once more.
#[test]
fn an_old_order_does_not_come_back() {
    let mut registry = MemRegistry::new();
    let payments = SeedSigner::generate(&mut Counts(3)).unwrap();
    registry.commit(&rows(&payments, ANNA)).unwrap();
    let until = DayStart::of(at(0)).plus_days(Span::days(10)).unwrap();
    let ban = order(ANNA, 1, Does::Ban { until }, &map_key(0));
    let unban = order(ANNA, 2, Does::Unban, &map_key(0));
    let mut hears = |index, signed: &SignedBytes| {
        let order = OperatorRowCmd {
            signed: signed.clone(),
        };
        let done = apply_operator(&registry, &SignedByTheOperator, &ctx(index), &order).unwrap();
        registry.commit(&done.changes).unwrap();
        let row = registry.account(&ANNA).unwrap().unwrap();
        (done.reply, row.ban_until)
    };
    assert_eq!(hears(1, &ban).1, Some(until));
    assert_eq!(hears(2, &unban).1, None);
    let stale = AccountOutcome::Stale { current: 2 };
    assert_eq!(hears(3, &ban), (stale, None));
}
