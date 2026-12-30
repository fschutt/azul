//! No row is lost on the way of a database to its own address, whoever writes in the meantime.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;

use azlin_proto::backup::read_export;
use azlin_proto::dbs::{Moved, Place};

use super::super::super::dbsetup::tests::{empty, Direct};
use super::*;

const AT_REL: &str = "https://rel.test";
const T0: i64 = 1_760_000_000;

/// The database `ctl` with every table, and an empty one for `rel`.
async fn both() -> (Client<Direct>, Client<Direct>) {
    let (ctl, rel) = (empty(), empty());
    let all = azlin_proto::schema::all();
    ctl.apply_schema(all).await.expect("every table");
    let own = azlin_proto::schema::alone(Db::Rel);
    rel.apply_schema(own).await.expect("the tables of rel");
    (ctl, rel)
}

/// Part `seq` of a release.
fn part(seq: i64, bytes: &str) -> Stmt {
    let sql = "insert into release_blobs (version, target, seq, bytes) values ('v1', 'x', ?, ?)";
    Stmt::new(sql, args![seq, bytes.as_bytes().to_vec()])
}

async fn write(at: &Client<Direct>, parts: &[Stmt]) {
    at.transaction(parts).await.expect("the parts");
}

async fn parts_at(at: &Client<Direct>) -> i64 {
    count_of(at, "release_blobs").await.expect("a count")
}

/// 45 parts of a release are more than one page.
#[tokio::test]
async fn every_row_is_copied_and_then_the_old_tables_go() {
    let (ctl, rel) = both().await;
    let parts: Vec<Stmt> = (0..45).map(|seq| part(seq, "bytes")).collect();
    write(&ctl, &parts).await;
    assert_eq!(where_are(&ctl, Db::Rel).await.expect("said"), Rows::AtCtl);
    let early = drop_tables(&ctl, Db::Rel).await.expect_err("too early");
    assert!(early.to_string().contains("stay"), "{early}");

    let copied = bring_over(&ctl, &rel, Db::Rel, AT_REL).await;
    assert_eq!(copied.expect("copied"), 45);
    assert_eq!(where_are(&ctl, Db::Rel).await.expect("said"), Rows::Copied);
    assert_eq!(parts_at(&rel).await, 45);

    // azctl deletes a part at the new address. It does not come back
    let gone = "delete from release_blobs where seq = 7";
    rel.execute(gone, vec![]).await.expect("deleted");
    let again = bring_over(&ctl, &rel, Db::Rel, AT_REL).await;
    assert_eq!(again.expect("a second run"), 0);
    assert_eq!(parts_at(&rel).await, 44);

    let dropped = drop_tables(&ctl, Db::Rel).await.expect("dropped");
    assert_eq!(dropped.rows, 45);
    assert_eq!(dropped.tables, tables(Db::Rel).len());
    let left = ctl.query("select version from release_blobs", vec![]).await;
    assert!(left.is_err(), "an old azctl hears that there is no table");
    let again = drop_tables(&ctl, Db::Rel).await.expect("a second run");
    assert_eq!(again, Dropped::default());
}

/// RED when another computer withdraws an image at the old address while the move goes on, and the image is active again afterwards.
#[tokio::test]
async fn the_old_tables_take_no_write_from_the_first_copied_row_on() {
    let (ctl, rel) = both().await;
    write(&ctl, &[part(0, "bytes")]).await;
    // cut off between the closing and the copy
    close(&ctl, Db::Rel, AT_REL).await.expect("closed");
    assert_eq!(where_are(&ctl, Db::Rel).await.expect("said"), Rows::Closed);
    for sql in [
        "insert into release_blobs (version, target, seq, bytes) values ('v1', 'x', 1, 'b')",
        "insert or replace into release_blobs (version, target, seq, bytes) values ('v1', 'x', 0, 'b')",
        "insert or ignore into approver_sets (seq, doc, sigs) values (1, 'd', 's')",
        "update release_blobs set seq = 5",
        "delete from release_blobs",
    ] {
        let refused = ctl.execute(sql, vec![]).await.expect_err(sql);
        assert!(refused.to_string().contains("rel has moved"), "{refused}");
    }
    assert_eq!(parts_at(&ctl).await, 1, "and they are read as before");
    let other = "insert into database_lists (server, number, key_gen, sig, body, made_at) values (1, 1, 0, 's', 'b', 1)";
    let other = ctl.execute(other, vec![]).await;
    other.expect("ctl takes its own rows");

    let other_place = bring_over(&ctl, &empty(), Db::Rel, "https://other.test").await;
    let why = other_place.expect_err("another address").to_string();
    assert!(why.contains(AT_REL) && why.contains("other.test"), "{why}");
    let copied = bring_over(&ctl, &rel, Db::Rel, AT_REL).await;
    assert_eq!(copied.expect("the next run"), 1);
    assert_eq!(parts_at(&rel).await, 1);
}

/// Which of the two rows is right? Nobody could say.
#[tokio::test]
async fn a_database_with_rows_of_its_own_is_not_taken() {
    let (ctl, rel) = both().await;
    write(&ctl, &[part(0, "here")]).await;
    write(&rel, &[part(0, "there")]).await;
    let refused = bring_over(&ctl, &rel, Db::Rel, AT_REL).await;
    let refused = refused.expect_err("rows").to_string();
    assert!(refused.contains("release_blobs") && refused.contains(AT_REL));
    assert_eq!(where_are(&ctl, Db::Rel).await.expect("said"), Rows::AtCtl);
    write(&ctl, &[part(1, "the old tables are open")]).await;
}

/// Two people begin in the same second, each with an address of his own. RED when the second one copies to his address and then says that the
/// rows are at the first one, where a part of them is missing.
#[tokio::test]
async fn the_address_of_the_first_run_is_the_one_that_counts() {
    let (ctl, rel) = both().await;
    write(&ctl, &[part(0, "bytes")]).await;
    // both have seen that there was no move, and the other one was faster
    close(&ctl, Db::Rel, "https://other.test")
        .await
        .expect("his");
    close(&ctl, Db::Rel, AT_REL)
        .await
        .expect("no error, and no row");
    let refused = bring_over(&ctl, &rel, Db::Rel, AT_REL).await;
    let refused = refused.expect_err("his address counts").to_string();
    assert!(refused.contains("other.test"), "{refused}");
    assert_eq!(parts_at(&rel).await, 0);
    assert_eq!(where_are(&ctl, Db::Rel).await.expect("said"), Rows::Closed);
}

/// Two databases, each at its own address.
struct TwoPlaces {
    ctl: Direct,
    rel: Direct,
}

impl HttpPost for TwoPlaces {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        _token: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let at = if url.starts_with(AT_REL) {
            &self.rel
        } else {
            &self.ctl
        };
        Box::pin(async move {
            let url = "http://db.test/v2/pipeline";
            at.post_json(url, None, body).await
        })
    }
}

/// A connection that knows the address of `rel`.
fn knows_rel(ctl: &Client<Direct>, rel: &Client<Direct>) -> Client<TwoPlaces> {
    looks_at(AT_REL, ctl, rel)
}

/// A connection that looks for `rel` at `url`.
fn looks_at(url: &str, ctl: &Client<Direct>, rel: &Client<Direct>) -> Client<TwoPlaces> {
    let at = TwoPlaces {
        ctl: ctl.http().clone(),
        rel: rel.http().clone(),
    };
    let place = Place::new(url, "a token".to_string().into());
    let moved = Moved::new(BTreeMap::from([(Db::Rel, place)]));
    Client::new(at, "https://ctl.test", None).with_moved(moved)
}

/// RED when an azctl on another computer goes on at the old address: it finds no image there, and the next `schema apply` makes the tables
/// anew, empty.
#[tokio::test]
async fn a_computer_that_does_not_know_the_new_address_is_told() {
    let (ctl, rel) = both().await;
    let none = elsewhere(&ctl, None).await.expect("no move");
    assert!(none.is_empty(), "{none:?}");
    close(&ctl, Db::Rel, AT_REL).await.expect("closed");
    let rel_is = Elsewhere {
        db: "rel".to_string(),
        url: AT_REL.to_string(),
        why: Why::NotKnown,
    };
    let found = elsewhere(&ctl, None).await.expect("moved");
    assert_eq!(found, [rel_is.clone()]);
    let wrong = looks_at("https://other.test", &ctl, &rel);
    let found = elsewhere(&wrong, None).await.expect("moved");
    assert_eq!(found, [rel_is], "it looks at a third address");
    let finds_it = elsewhere(&ctl, Some(Db::Rel)).await;
    assert!(finds_it.expect("`azctl db move rel`").is_empty());
    // somebody has written the address into ctl.toml by hand, and only a part of the rows is there
    let knows = knows_rel(&ctl, &rel);
    let half = elsewhere(&knows, None).await.expect("known");
    assert_eq!(half.len(), 1, "{half:?}");
    assert_eq!(half[0].why, Why::HalfCopied);
    let moves = elsewhere(&knows, Some(Db::Rel)).await;
    assert!(moves.expect("`azctl db move rel`").is_empty());
    let copied = bring_over(&ctl, &rel, Db::Rel, AT_REL).await;
    copied.expect("the rest of the rows");
    let known = elsewhere(&knows, None).await.expect("known");
    assert!(known.is_empty(), "{known:?}");
    // a name that this version has never heard of
    let newer = "insert into moved_databases (db, url, closed_at) values ('later', 'u', 1)";
    ctl.execute(newer, vec![]).await.expect("a row");
    let left = elsewhere(&knows, None).await.expect("moved");
    assert_eq!(left.len(), 1, "{left:?}");
}

/// RED when the daily backup has no release in it after `azctl db move`, or the old one that still lies at the address of `ctl`: nobody
/// would see it before the day the backup is needed.
#[tokio::test]
async fn the_backup_has_the_rows_of_a_database_that_was_moved() {
    let (ctl, rel) = both().await;
    write(&ctl, &[part(0, "old")]).await;
    let copied = bring_over(&ctl, &rel, Db::Rel, AT_REL).await;
    assert_eq!(copied.expect("copied"), 1);
    write(&rel, &[part(1, "new")]).await;

    let both = knows_rel(&ctl, &rel);
    let export = read_export(&both, "trial", T0).await.expect("a backup");
    let names: Vec<String> = export.tables.iter().map(|t| t.name.clone()).collect();
    let ours: Vec<String> = azlin_proto::schema::tables().into_iter().collect();
    assert_eq!(names, ours, "every table once");
    let parts = export.tables.iter().find(|t| t.name == "release_blobs");
    assert_eq!(parts.expect("the table").rows.len(), 2);

    // the move is over, and another computer does not know the new address
    drop_tables(&ctl, Db::Rel).await.expect("dropped");
    let refused = read_export(&ctl, "trial", T0).await;
    let why = refused.expect_err("a backup without the releases");
    assert!(why.to_string().contains("no table of rel."), "{why}");
    read_export(&both, "trial", T0).await.expect("still whole");
}
