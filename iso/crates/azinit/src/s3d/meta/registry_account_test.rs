//! What a server knows of an account of azlin/1, from its copy of the registry.

use azlin_proto::contract4::native::Right;
use azlin_proto::raft::RaftRequest;
use azlin_proto::units::ByteSize;
use azlin_regbase::{DayStart, MemberId};
use azlin_registry::check::{About, Asker};
use azlin_registry::rows::AccountRow;
use azlin_registry::testkit::Fixture;
use azlin_registry::{Change, RegistryStore};
use azlin_seams::ByteCount;
use tempfile::TempDir;

use super::super::super::db::MetaDb;
use super::super::bed_tests::{opened_by, put, Opened, NOW};
use super::*;
use crate::s3d::native::account::Writes;
use crate::s3d::native::answer::Refused;

const ANNA: MemberId = MemberId::from_bytes([0xa; 16]);
const BOB: MemberId = MemberId::from_bytes([0xb; 16]);
const PLAN: u64 = 1_000;

/// A server that has read the first entry of Anna's account, which made its row.
struct Server {
    sm: StateMachine,
    _dir: TempDir,
}

fn server(anna: &Opened) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let (db, snaps) = (dir.path().join("meta.db"), dir.path().join("snaps"));
    let sm = StateMachine::open(&db, &snaps).unwrap();
    let server = Server { sm, _dir: dir };
    server.reads(&anna.rows);
    server.changes(&anna.owner.who.account, |row| {
        row.quota = ByteCount::new(PLAN)
    });
    server
}

impl Server {
    fn reads(&self, rows: &[Change]) {
        let db = self.sm.lock();
        SqlRegistry::new(&db.conn).commit(rows).unwrap();
    }

    fn changes(&self, account: &AccountId, change: impl FnOnce(&mut AccountRow)) {
        let row = SqlRegistry::new(&self.sm.lock().conn).account(account);
        let mut row = row.unwrap().unwrap();
        change(&mut row);
        self.reads(&[Change::PutAccount(row)]);
    }

    fn does(&self, sql: &str) {
        self.sm.lock().conn.execute_batch(sql).unwrap();
    }

    /// The account gets a file of so many bytes.
    fn stores(&self, account: &AccountId, bytes: u64) {
        let mut file = put("s/a", NOW);
        if let RaftRequest::Put { bucket, meta, .. } = &mut file {
            *bucket = Bucket::of(account).as_str().to_string();
            meta.size = ByteSize::new(bytes);
        }
        let db = self.sm.lock();
        let tx = db.conn.unchecked_transaction().unwrap();
        MetaDb::apply_logged(&tx, 1, Some(1), &file, &db.checker).unwrap();
        tx.commit().unwrap();
    }

    async fn knows(&self, id: AccountId) -> Result<Option<Account>, MetaError> {
        account(&self.sm, id, LeaderTime::from_secs(NOW)).await
    }

    /// What this server says when `who` wants to change something in his account.
    async fn lets_in(&self, who: &Opened) -> Result<(May, Option<Account>), MetaError> {
        let whether = Whether {
            asker: Asker::Known(Box::new(who.owner.clone())),
            right: Right::Own,
            about: About::Account,
        };
        enters(&self.sm, whether, LeaderTime::from_secs(NOW + 1)).await
    }
}

/// Anna opened her account over azlin/1. Its row stands in the registry, and the control database has never heard of it. RED when
/// the account is looked for in the table `buckets`: nobody could sign in then.
#[tokio::test]
async fn an_account_is_known_by_its_row_in_the_registry() {
    let anna = opened_by(ANNA);
    let id = anna.owner.who.account;
    let server = server(&anna);
    let of_her = server.knows(id).await.unwrap().unwrap();
    assert_eq!(of_her.may_read(), Ok(()));
    let room = of_her.room(Writes::Files).unwrap();
    assert_eq!((room.line(0), of_her.used().all()), (PLAN, 0));
    let group = group_of(&server.sm, id).await.unwrap();
    assert_eq!(group, Some(MetaGroupId::FIRST));

    let nobody = AccountId::from_bytes([0xee; 16]);
    assert_eq!(server.knows(nobody).await.unwrap(), None);
    assert_eq!(group_of(&server.sm, nobody).await.unwrap(), None);

    server.stores(&id, 400);
    let of_her = server.knows(id).await.unwrap().unwrap();
    assert_eq!(
        of_her.used(),
        Used {
            own: 400,
            beside: 0
        }
    );
}

/// The disk of a server is damaged. RED when it then says "there is no such account": the device throws its credential away, and the
/// other servers would have let it in.
#[tokio::test]
async fn rows_that_cannot_be_read_are_not_missing_rows() {
    let anna = opened_by(ANNA);
    let id = anna.owner.who.account;
    let server = server(&anna);
    server.does("alter table reg_account rename to reg_account_gone");
    let read = server.knows(id).await;
    assert!(read.is_err(), "{read:?}");
    let read = group_of(&server.sm, id).await;
    assert!(read.is_err(), "{read:?}");
    let read = server.lets_in(&anna).await;
    assert!(read.is_err(), "{read:?}");
}

/// The bytes of an account are counted in a table of their own, and that one is damaged. RED when the account then has "nothing": it
/// could store its whole plan a second time.
#[tokio::test]
async fn bytes_that_cannot_be_read_are_not_zero() {
    let anna = opened_by(ANNA);
    let id = anna.owner.who.account;
    let server = server(&anna);
    server.stores(&id, 400);
    server.does("alter table bucket_usage rename to bucket_usage_gone");
    let read = server.knows(id).await;
    assert!(read.is_err(), "{read:?}");
}

/// Deleted files are kept for some days. They count against the plan only as far as they are more than the plan. RED when they count
/// from the first byte: whoever deletes to make room would get none for weeks.
#[tokio::test]
async fn deleted_files_count_beyond_the_plan() {
    let anna = opened_by(ANNA);
    let id = anna.owner.who.account;
    let server = server(&anna);
    let bucket = Bucket::of(&id);
    for (deleted, beside) in [(PLAN, 0), (PLAN + 7, 7)] {
        let bucket = bucket.as_str();
        server.does(&format!(
            "insert or replace into bucket_retained(bucket, bytes) values('{bucket}', {deleted})"
        ));
        let of_her = server.knows(id).await.unwrap().unwrap();
        assert_eq!(of_her.used(), Used { own: 0, beside });
    }
}

/// Whoever may comes in together with the account that he asks about. RED when only the right is looked up: a question about a closed
/// account would then go on, because the registry says yes to its people.
#[tokio::test]
async fn whoever_comes_in_comes_with_the_account() {
    let anna = opened_by(ANNA);
    let id = anna.owner.who.account;
    let server = server(&anna);
    let (may, account) = server.lets_in(&anna).await.unwrap();
    assert!(
        matches!(&may, May::Yes(yes) if yes.owner == Some(id)),
        "{may:?}"
    );
    assert_eq!(account.unwrap().may_read(), Ok(()));

    let yesterday = LeaderTime::from_secs(NOW - 86_400);
    server.changes(&id, |row| row.ban_until = Some(DayStart::of(yesterday)));
    let (may, account) = server.lets_in(&anna).await.unwrap();
    if let May::Yes(_) = may {
        assert_eq!(account.unwrap().may_read(), Err(Refused::Shut));
    }
    assert_eq!(
        server.knows(id).await.unwrap().unwrap().may_read(),
        Err(Refused::Shut)
    );

    // Bob has the same phone, and was never in her account
    let (may, account) = server.lets_in(&opened_by(BOB)).await.unwrap();
    assert!(!matches!(may, May::Yes(_)), "{may:?}");
    assert_eq!(account, None);
}
