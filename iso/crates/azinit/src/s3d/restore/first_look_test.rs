//! What the operator has said since the copy was made, in the database that a restore prepares.

use std::num::NonZeroU64;

use azlin_creds::{sign_entitlement, EntitlementClaims, EntitlementFor, SeedSigner, Signer};
use azlin_keycert::{Role, SignerRevocation};
use azlin_keys::{Entropy, EntropyError, Span};
use azlin_oprows::{AccountOrder, Does, Said};
use azlin_proto::control::ReadOnlyWhy;
use azlin_proto::placement::fixture::{dc, first, map_key, root, server, vouched, CLUSTER};
use azlin_proto::placement::map::{PaymentsKey, Rule};
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::placement::ClusterMap;
use azlin_proto::units::UnixSecs;
use azlin_regbase::{AccountKind, DayStart, EntitlementState, Features, RegionSet, SignedBytes};
use azlin_registry::account::{EntitlementError, EntitlementVerifier};
use azlin_seams::ByteCount;

use super::super::start::tests::{here, Lost, NOW};
use super::super::start::{NotPrepared, PREPARED};
use super::*;
use crate::s3d::native::pay::Entitlements;
use crate::s3d::BuildKind;

/// When the operator signed the maps and the map key.
pub(in crate::s3d::restore) const SIGNED: i64 = 1_790_000_000;

const DAY: u64 = 86_400;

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

/// The payments key that the map of the lost storage names, and somebody stole it.
fn stolen() -> SeedSigner {
    SeedSigner::generate(&mut Counts(1)).unwrap()
}

/// The one that came after it.
fn next() -> SeedSigner {
    SeedSigner::generate(&mut Counts(2)).unwrap()
}

fn named(key: &SeedSigner) -> PaymentsKey {
    PaymentsKey {
        key: PublicKeys::from_bytes(key.public().keys()).unwrap(),
        from: SIGNED,
        until: None,
    }
}

/// The map in the rows of the copy.
pub(in crate::s3d::restore) fn map_of_the_lost() -> ClusterMap {
    let mut map = first(CLUSTER, Rule::ONE_SERVER, SIGNED);
    map.dcs.push(dc(1));
    map.servers.push(server(1, 1));
    map.seeds = vec![1];
    map.payments = vec![named(&stolen())];
    map
}

/// The newest one. The stolen key is no longer in it.
pub(in crate::s3d::restore) fn map_of_today() -> ClusterMap {
    let mut map = map_of_the_lost().successor(SIGNED);
    map.payments = vec![named(&next())];
    map
}

/// A server that has read `maps`, and the operator has given no orders.
fn reads(maps: &[&ClusterMap]) -> Says {
    let state = MapState::load(CLUSTER, Some(root().id()), BuildKind::Release, None);
    let key = map_key(0);
    let rows: Vec<_> = maps.iter().map(|map| key.sign(map).unwrap()).collect();
    state.judge(&[vouched(&key, SIGNED)], &rows, SIGNED);
    Says {
        maps: Arc::new(state),
        orders: Orders::default(),
    }
}

/// The same with one map, which counts.
pub(in crate::s3d::restore) fn says(map: &ClusterMap) -> Says {
    let says = reads(&[map]);
    let took = says.maps.current().map(|current| current.map.epoch);
    assert_eq!(took, Some(map.epoch));
    says
}

/// `lost` comes back in an empty folder after the operator has said `says`.
fn comes_back(lost: &Lost, says: &Says) -> Result<MetaDb, NotPrepared> {
    let folder = lost.folder();
    if folder.exists() {
        std::fs::remove_dir_all(&folder).unwrap();
    }
    lost.prepares(&folder, says, &here())?;
    Ok(MetaDb::open(&folder.join(PREPARED)).unwrap())
}

fn prepared(lost: &Lost, says: &Says) -> MetaDb {
    comes_back(lost, says).unwrap()
}

/// Whether a paper about Anna's account that `key` has signed today counts by the rows of `db`.
fn counts(db: &MetaDb, lost: &Lost, key: &SeedSigner) -> Result<(), EntitlementError> {
    let today = DayStart::of(LeaderTime::from_secs(NOW));
    let claims = EntitlementClaims {
        whom: EntitlementFor::Account(lost.anna),
        kind: AccountKind::Personal,
        seats: 1,
        quota: ByteCount::new(1_000_000_000),
        retention: Span::days(30),
        features: Features::empty(),
        period_until: today.plus_days(Span::days(30)),
        state: EntitlementState::Active,
        regions_allowed: RegionSet::empty(),
        issued_at: today,
        version: 1,
    };
    let paper = sign_entitlement(key, claims, &mut Counts(9)).unwrap();
    let paper = SignedBytes::new(paper.encode().unwrap()).unwrap();
    let anchors = SqlRegistry::new(&db.conn).anchors().unwrap();
    let now = LeaderTime::from_secs(NOW);
    let facts = Entitlements.verify(&paper, &lost.anna, &anchors, now);
    facts.map(drop)
}

/// The payments key was stolen after the copy, and the newest map does not name it. RED when the prepared database has the keys of the copy: the
/// thief would get storage until the leader looks for the first time.
#[test]
fn no_paper_is_taken_before_the_newest_map_is_there() {
    let lost = Lost::new();
    assert_eq!(counts(&lost.rows, &lost, &stolen()), Ok(()));
    let db = prepared(&lost, &says(&map_of_today()));
    let unknown = Err(EntitlementError::UnknownKey);
    assert_eq!(counts(&db, &lost, &stolen()), unknown);
    assert_eq!(counts(&db, &lost, &next()), Ok(()));
    let taken = SqlRegistry::new(&db.conn).taken_map().unwrap().unwrap();
    assert_eq!(taken.memory.epoch, map_of_today().epoch);
}

/// The map is still that of the copy, and the operator has ended the stolen key and locked Anna's account.
#[test]
fn an_ended_key_and_a_locked_account_are_so_from_the_first_second() {
    let lost = Lost::new();
    let by = map_key(0);
    let from = UnixSecs::new(i64::try_from(NOW - 2 * DAY).unwrap());
    let end = SignerRevocation::issue(Role::Payments, stolen().public().id(), from, &by).unwrap();
    let lock = Said {
        account: lost.anna,
        number: NonZeroU64::new(1).unwrap(),
        day: DayStart::of(LeaderTime::from_secs(NOW - DAY)),
        does: Does::Lock,
    };
    let lock = AccountOrder::issue(lock, &by).unwrap();
    let mut said = says(&map_of_the_lost());
    let is_locked = |db: &MetaDb| {
        let anna = SqlRegistry::new(&db.conn).account(&lost.anna);
        anna.unwrap().unwrap().holds.contains(ReadOnlyWhy::Operator)
    };
    let before = prepared(&lost, &said);
    assert_eq!(counts(&before, &lost, &stolen()), Ok(()));
    assert!(!is_locked(&before));
    drop(before);

    said.orders = Orders {
        ends: vec![vec![row(1, end.to_text())]],
        accounts: vec![vec![row(1, lock.to_text())]],
    };
    let db = prepared(&lost, &said);
    let revoked = Err(EntitlementError::KeyRevoked);
    assert_eq!(counts(&db, &lost, &stolen()), revoked);
    assert!(is_locked(&db));
}

fn row(at: i64, text: String) -> Row {
    Row {
        at,
        about: String::new(),
        text,
    }
}

/// Without the newest map nobody knows whose papers count, so the server prepares nothing. RED when two maps with one number are taken for a
/// map key that is there already.
#[test]
fn without_a_map_that_counts_there_is_no_restore() {
    let mut other = map_of_today();
    other.payments = vec![named(&stolen())];
    let two = [&map_of_the_lost(), &map_of_today()];
    let disputed = reads(&two);
    let key = map_key(0);
    let one_more = key.sign(&other).unwrap();
    let keys = disputed.maps.key_rows();
    disputed.maps.judge(&keys, &[one_more], SIGNED);
    assert!(disputed.maps.dispute().is_some());
    let mut nobody_pays = map_of_today();
    nobody_pays.payments = Vec::new();
    let lost = Lost::new();
    let why = |says: &Says| match comes_back(&lost, says).map(drop) {
        Err(NotPrepared::NotBrought(why)) => why,
        other => panic!("{other:?}"),
    };
    assert!(matches!(why(&reads(&[])), NotBrought::NoMap));
    assert!(matches!(why(&disputed), NotBrought::NoMap));
    let no_key = why(&says(&nobody_pays));
    let expected = MapRefused::NoPaymentsKey;
    assert!(matches!(no_key, NotBrought::Map(why) if why == expected));
}

/// A control database with these rows in both tables, or with this fault.
struct Database(Result<Vec<Row>, Stopped>);

impl Tables for Database {
    async fn page(&self, _table: Table, after: i64) -> Result<Vec<Row>, Stopped> {
        let rows = self.0.clone()?.into_iter();
        Ok(rows.filter(|row| row.at > after).take(500).collect())
    }
}

/// RED when the restore goes on although nobody could read who is locked. A database without the tables is the wrong one, or one that itself
/// came back from an older copy.
#[tokio::test]
async fn orders_that_cannot_be_read_stop_the_restore() {
    let silent = Stopped::Waits("no answer".into());
    let without = Stopped::NoSuchTable("no such table".into());
    for (fault, word) in [(silent, "no answer"), (without, "azctl schema apply")] {
        let why = Orders::read(&Database(Err(fault))).await.unwrap_err();
        assert!(why.contains(word) && why.contains("key_ends"), "{why}");
    }
    let empty = Orders::read(&Database(Ok(Vec::new()))).await.unwrap();
    assert_eq!(empty.page(Table::KeyEnds, i64::MIN).await, Ok(Vec::new()));
}

/// The leader's look goes through the pages by the place of the last row. RED when a page is left out or comes twice.
#[tokio::test]
async fn the_orders_are_read_to_the_last_row() {
    let all: Vec<Row> = (1..=1_201).map(|at| row(at, at.to_string())).collect();
    let orders = Orders::read(&Database(Ok(all.clone()))).await.unwrap();
    for table in [Table::KeyEnds, Table::AccountOrders] {
        let (mut read, mut after) = (Vec::new(), i64::MIN);
        loop {
            let page = orders.page(table, after).await.unwrap();
            let Some(last) = page.last() else { break };
            after = last.at;
            read.extend(page);
        }
        assert_eq!(read, all, "{table:?}");
    }
}
