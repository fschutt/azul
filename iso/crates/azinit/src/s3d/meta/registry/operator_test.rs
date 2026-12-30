//! From a row of the control database to the row in the registry, with real signatures and the real statements.

use std::num::NonZeroU64;

use azlin_oprows::{AccountOrder, Said};
use azlin_proto::control::ReadOnlyWhy;
use azlin_proto::placement::fixture::{map_key, map_key_of, root_of};
use azlin_proto::placement::sign::MapKey;
use azlin_regbase::{AccountKind, DayStart, SignerId};
use azlin_registry::rows::KeyKind;
use azlin_registry::testkit::Fixture;
use azlin_registry::{AccountRow, Change};

use super::super::leader_tests::{Leader, T0};
use super::super::look::look;
use super::*;
use crate::s3d::s3::fake_turso_tests::FakeTurso;
use crate::util::http::control_client;

const ANNA: AccountId = AccountId::from_bytes([0xa0; 16]);
const BOB: AccountId = AccountId::from_bytes([0xb0; 16]);
const QUIET: [Notice; 0] = [];

impl Notice {
    fn text(&self) -> &str {
        match self {
            Notice::Orders(text) | Notice::SchemaBehind(text) => text,
        }
    }
}

/// The control database, and the client that a server has for it.
struct Database {
    turso: FakeTurso,
    client: ControlClient,
}

impl Tables for Database {
    async fn page(&self, table: Table, after: i64) -> Result<Vec<Row>, Stopped> {
        page_of(&self.client, table, after).await
    }
}

impl Database {
    fn new() -> Database {
        let turso = FakeTurso::start();
        let client = control_client(turso.url(), None);
        Database { turso, client }
    }

    /// AzCtl writes an order that `by` has signed.
    fn order(&self, account: AccountId, number: u64, does: Does, by: &MapKey) {
        let said = Said {
            account,
            number: NonZeroU64::new(number).unwrap(),
            day: DayStart::of(LeaderTime::from_secs(T0)),
            does,
        };
        let text = AccountOrder::issue(said, by).unwrap().to_text();
        self.turso.exec(&format!(
            "insert into account_orders(account, number, text, made_at) values('{account}', {number}, '{text}', 0)"
        ));
    }

    /// AzCtl writes that a key has ended.
    fn end(&self, role: Role, key: SignerId, from: u64, by: &MapKey) {
        let from = UnixSecs::new(i64::try_from(from).unwrap());
        let text = SignerRevocation::issue(role, key, from, by)
            .unwrap()
            .to_text();
        let name: String = key.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
        self.turso.exec(&format!(
            "insert into key_ends(key, text, made_at) values('{name}', '{text}', 0) on conflict (key) do update set text = excluded.text"
        ));
    }
}

/// A leader with Anna's account and Bob's.
async fn leader() -> Leader {
    let leader = Leader::new().await;
    let accounts = [ANNA, BOB].map(|id| Change::PutAccount(fresh(id)));
    leader.commit(&accounts);
    leader
}

fn fresh(account: AccountId) -> AccountRow {
    Fixture::new().account_row(account, AccountKind::Personal)
}

async fn row(leader: &Leader, account: AccountId) -> AccountRow {
    let row = look(&leader.sm, move |view| view.account(&account)).await;
    row.unwrap().unwrap()
}

async fn is_locked(leader: &Leader, account: AccountId) -> bool {
    row(leader, account)
        .await
        .holds
        .contains(ReadOnlyWhy::Operator)
}

/// The operator locks Anna's account. A minute later everything is as it should be, and no entry is written.
#[tokio::test]
async fn an_order_in_the_database_is_carried_out_once() {
    let (leader, database) = (leader().await, Database::new());
    database.order(ANNA, 1, Does::Lock, &map_key(0));
    let mut operator = Operator::default();
    let before = leader.entries();
    assert_eq!(operator.look(&leader, &database).await, QUIET);
    assert!(is_locked(&leader, ANNA).await);
    assert!(!is_locked(&leader, BOB).await);
    assert_eq!(leader.entries(), before + 1);
    // another server leads now and looks at the same rows
    assert_eq!(Operator::default().look(&leader, &database).await, QUIET);
    assert_eq!(operator.look(&leader, &database).await, QUIET);
    assert_eq!(leader.entries(), before + 1);
}

/// The metadata went back to a copy from before all of it. The orders come again, and the lock that was taken away stays away. RED when
/// somebody keeps a list of what was sent, and when order 2 goes before order 1.
#[tokio::test]
async fn a_group_that_was_set_back_gets_the_orders_again_in_their_order() {
    let (leader, database) = (leader().await, Database::new());
    for (number, does) in (1..).zip([Does::Lock, Does::LinksOff, Does::Unlock]) {
        database.order(ANNA, number, does, &map_key(0));
    }
    let mut operator = Operator::default();
    for _ in 0..2 {
        leader.commit(&[Change::PutAccount(fresh(ANNA))]);
        assert_eq!(operator.look(&leader, &database).await, QUIET);
        let anna = row(&leader, ANNA).await;
        assert_eq!((anna.operator_seq, anna.links_disabled), (3, true));
        assert!(!is_locked(&leader, ANNA).await);
    }
}

/// Somebody with a token of the control database adds a row that locks Anna's account, and one that is no order at all. Neither is sent, and
/// the operator hears of each once. His own order about Bob goes.
#[tokio::test]
async fn a_row_that_the_operator_did_not_sign_is_told_and_not_sent() {
    let (leader, database) = (leader().await, Database::new());
    let his = map_key_of(&root_of(9), 0, 9);
    database.order(ANNA, 1, Does::Lock, &his);
    database.turso.exec(
        "insert into account_orders(account, number, text, made_at) values('nobody', 7, 'lock them all', 0)",
    );
    database.order(BOB, 1, Does::Lock, &map_key(0));
    let mut operator = Operator::default();
    let before = leader.entries();
    let told = operator.look(&leader, &database).await;
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[0].text().contains("a0a0a0a0 1"), "{told:?}");
    assert!(told[1].text().contains("nobody 7"), "{told:?}");
    assert_eq!(leader.entries(), before + 1);
    assert!(!is_locked(&leader, ANNA).await);
    assert!(is_locked(&leader, BOB).await);
    assert_eq!(operator.look(&leader, &database).await, QUIET);
    // it is there a day later too, and the alert must not go away
    leader.days_later(1);
    assert_eq!(operator.look(&leader, &database).await, told);
}

/// The table of the orders comes with a newer schema, and nobody has applied it. The ends of keys go on, and the operator hears what to do.
#[tokio::test]
async fn a_database_without_the_table_is_told() {
    let (leader, database) = (leader().await, Database::new());
    let payments = look(&leader.sm, |view| Ok(view.anchors()?.payments)).await;
    let key = payments.unwrap()[0].id();
    database.end(Role::Payments, key, T0, &map_key(0));
    database.turso.exec("drop table account_orders");
    let before = leader.entries();
    let told = Operator::default().look(&leader, &database).await;
    assert!(
        matches!(told.as_slice(), [Notice::SchemaBehind(text)] if text.contains("account_orders")),
        "{told:?}"
    );
    assert_eq!(leader.entries(), before + 1);
}

/// An account that somebody pays for cannot be archived. The operator hears that his order did nothing, and the next one about the account is carried out.
#[tokio::test]
async fn an_order_that_a_rule_refuses_is_told_with_the_reason() {
    let (leader, database) = (leader().await, Database::new());
    database.order(ANNA, 1, Does::Archive, &map_key(0));
    database.order(ANNA, 2, Does::Lock, &map_key(0));
    let mut operator = Operator::default();
    let told = operator.look(&leader, &database).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].text().contains("order 1") && told[0].text().contains("still_paid"));
    assert!(is_locked(&leader, ANNA).await);
    assert_eq!(operator.look(&leader, &database).await, QUIET);
}

/// A payments key was stolen a week ago. RED when a later word moves the day of the theft, or when a word about a key that no map names is
/// a fault.
#[tokio::test]
async fn a_payments_key_ends_in_the_registry() {
    let (leader, database) = (leader().await, Database::new());
    let windows = || look(&leader.sm, |view| Ok(view.anchors()?.payments));
    let key = windows().await.unwrap()[0].id();
    let nobodys = SignerId::from_bytes([0x5e; SignerId::LEN]);
    database.end(Role::Payments, key, T0 - 1_000, &map_key(0));
    database.end(Role::Group, nobodys, T0, &map_key(0));
    let mut operator = Operator::default();
    let before = leader.entries();
    for _ in 0..2 {
        assert_eq!(operator.look(&leader, &database).await, QUIET);
        let from = windows().await.unwrap()[0].revoked_from;
        assert_eq!(from, Some(LeaderTime::from_secs(T0 - 1_000)));
        assert_eq!(leader.entries(), before + 1);
    }
}

/// The operator finds out that the key was stolen earlier than he thought. AzCtl puts the new word into the row that is there. RED when a look goes
/// on behind the last row that it has read.
#[tokio::test]
async fn a_new_word_in_an_old_row_is_read() {
    let (leader, database) = (leader().await, Database::new());
    let windows = || look(&leader.sm, |view| Ok(view.anchors()?.payments));
    let key = windows().await.unwrap()[0].id();
    let mut operator = Operator::default();
    for from in [T0 - 1_000, T0 - 200_000] {
        database.end(Role::Payments, key, from, &map_key(0));
        assert_eq!(operator.look(&leader, &database).await, QUIET);
        let ended = windows().await.unwrap()[0].revoked_from;
        assert_eq!(ended, Some(LeaderTime::from_secs(from)));
    }
}

/// A key of the metadata group was stolen, and the word about it came into the database.
#[tokio::test]
async fn a_key_of_the_group_ends_in_the_registry() {
    let (leader, database) = (Leader::founded().await, Database::new());
    let active = leader.key_rows();
    let active = active.active(KeyKind::Credential).unwrap().public.id();
    database.end(Role::Group, active, T0, &map_key(0));
    let mut operator = Operator::default();
    let before = leader.entries();
    for _ in 0..2 {
        assert_eq!(operator.look(&leader, &database).await, QUIET);
        let rows = leader.key_rows();
        assert_eq!(rows.with_id(&active).unwrap().state, KeyState::Revoked);
        assert_eq!(leader.entries(), before + 1);
    }
}

/// Somebody has the operator's key for one night and locks one account after the other.
#[tokio::test]
async fn the_twenty_first_order_in_an_hour_is_told() {
    let (leader, database) = (leader().await, Database::new());
    for number in 1..=20 {
        // to unlock takes nothing away
        database.order(ANNA, 2 * number, Does::Lock, &map_key(0));
        database.order(ANNA, 2 * number + 1, Does::Unlock, &map_key(0));
    }
    let mut operator = Operator::default();
    assert_eq!(operator.look(&leader, &database).await, QUIET);
    database.order(BOB, 1, Does::LinksOff, &map_key(0));
    let told = operator.look(&leader, &database).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].text().starts_with("21 orders"), "{told:?}");
}

/// The control database is away for a while. Its orders are there when it is back.
#[tokio::test]
async fn without_the_database_the_orders_wait() {
    let (leader, database) = (leader().await, Database::new());
    database.order(ANNA, 1, Does::Lock, &map_key(0));
    let mut operator = Operator::default();
    let before = leader.entries();
    database.turso.answer(false);
    assert_eq!(operator.look(&leader, &database).await, QUIET);
    assert_eq!(leader.entries(), before);
    database.turso.answer(true);
    assert_eq!(operator.look(&leader, &database).await, QUIET);
    assert!(is_locked(&leader, ANNA).await);
}

/// 501 orders do not fit on one page.
#[tokio::test]
async fn the_second_page_is_read_too() {
    let (leader, database) = (leader().await, Database::new());
    database.turso.exec(
        "with recursive n(i) as (select 1 union all select i + 1 from n where i < 500)
         insert into account_orders(account, number, text, made_at) select 'c0', i, 'no order', 0 from n",
    );
    database.order(ANNA, 1, Does::Lock, &map_key(0));
    let told = Operator::default().look(&leader, &database).await;
    assert_eq!(told.len(), 500);
    assert!(is_locked(&leader, ANNA).await);
}
