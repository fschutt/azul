//! A database moves in one order only, and no row is lost on the way.

use azlin_proto::backup::read_export;
use azlin_proto::dbs::{Moved, Place};
use azlin_proto::placement::endpoints::Database;
use azlin_proto::placement::fixture::{databases_at, issuer, map_key, vouched};
use azlin_proto::placement::sign::key_trust;

use super::super::dbsetup::tests::{empty, Direct};
use super::*;

const T0: i64 = 1_760_000_000;
const AT_CTL: &str = "libsql://azlin-trial.turso.test";
const AT_REL: &str = "libsql://azlin-trial-rel.turso.test";

/// The addresses of a cluster; `moved`: `rel` has its own.
fn addresses(moved: bool) -> Vec<Address> {
    let at = |of, url: &str, databases: &[Database]| Address {
        of,
        url: url.to_string(),
        databases: databases.to_vec(),
    };
    let rest = [
        Database::Ctl,
        Database::Fleet,
        Database::Tele,
        Database::Bulk,
    ];
    if moved {
        vec![
            at(Db::Ctl, AT_CTL, &rest),
            at(Db::Rel, AT_REL, &[Database::Rel]),
        ]
    } else {
        let all: Vec<Database> = lists::of_a_server().collect();
        vec![at(Db::Ctl, AT_CTL, &all)]
    }
}

/// List `number` of `server`, as the operator signed it; `moved`: it names the new address of `rel`.
fn list(server: ServerId, number: u64, moved: bool) -> (ServerId, DatabaseList) {
    let key = map_key(0);
    let trust = key_trust(Some(&issuer()), &[], &[vouched(&key, T0)]);
    let url = |db| match db {
        Database::Rel if moved => AT_REL.to_string(),
        _ => AT_CTL.to_string(),
    };
    let signed = databases_at(server, number, &key, url);
    (server, signed.check(&trust, T0).expect("the operator's"))
}

/// RED when the old tables go while server 2 still reads there: it finds no release, or writes where nobody looks any more.
#[test]
fn nothing_leaves_the_old_place_before_every_server_says_that_it_has_moved() {
    let servers = [1, 2];
    let uses = |number| Ok(HeldList::Uses { number });
    let refused = |uses, offered| {
        let databases = vec!["rel".to_string()];
        Ok(HeldList::Refused {
            uses,
            offered,
            databases,
        })
    };
    let look = |moved: bool, lists: &[(ServerId, DatabaseList)], says| {
        let lists: BTreeMap<_, _> = lists.iter().cloned().collect();
        let says: BTreeMap<_, _> = [1, 2].into_iter().zip(says).collect();
        stage(Db::Rel, &addresses(moved), &servers, &lists, &says)
    };

    assert_eq!(look(false, &[], [uses(1), uses(1)]), Stage::NotBegun);
    // server 2 uses a list, but no list with the new address was made for it
    let half = [list(1, 5, true), list(2, 5, false)];
    assert_eq!(
        look(true, &half, [uses(5), uses(5)]),
        Stage::ListsMissing(vec![2])
    );
    let all = [list(1, 6, true), list(2, 9, true)];
    for (says, why) in [
        (uses(8), NotYet::OlderList { uses: 8, wanted: 9 }),
        (Ok(HeldList::None), NotYet::NoList),
        (Err(NotYet::Quiet), NotYet::Quiet),
        (
            refused(8, 9),
            NotYet::DidNotOpen {
                offered: 9,
                databases: vec!["rel".to_string()],
            },
        ),
    ] {
        assert_eq!(
            look(true, &all, [uses(6), says]),
            Stage::Waiting(vec![(2, why)])
        );
    }
    let changed = Stage::Changed(EverybodyMoved(()));
    assert_eq!(look(true, &all, [uses(6), uses(9)]), changed);
    // server 2 has a list that is in no table any more: it may lead to the old address
    for says in [uses(10), refused(9, 10)] {
        let missing = Stage::ListsMissing(vec![2]);
        assert_eq!(look(true, &all, [uses(6), says]), missing);
    }
    // a server that has never reported
    let lists: BTreeMap<_, _> = all.into_iter().collect();
    let says = BTreeMap::from([(1, uses(6))]);
    let never = NotYet::NoWord(NoWord::NoRow);
    assert_eq!(
        stage(Db::Rel, &addresses(true), &servers, &lists, &says),
        Stage::Waiting(vec![(2, never)])
    );
}

/// What a database holds: a number for each table.
async fn counts<H: HttpPost>(client: &Client<H>, tables: &[&str]) -> Vec<i64> {
    let mut all = Vec::new();
    for table in tables {
        let sql = format!("select count(*) as n from {table}");
        all.push(count_of(client, &sql).await.expect(table));
    }
    all
}

/// 45 parts of a release are more than one page. One of them was changed at the new place already: the old one does not come over it.
#[tokio::test]
async fn every_row_is_copied_once_and_then_the_old_tables_go() {
    let (old, new) = (empty(), empty());
    for place in [&old, &new] {
        let schema = azlin_proto::schema::alone(Db::Rel);
        place.apply_schema(schema).await.expect("the tables");
    }
    let part = |seq: i64, bytes: &str| {
        let sql =
            "insert into release_blobs (version, target, seq, bytes) values ('v1', 'x', ?, ?)";
        Stmt::new(sql, args![seq, bytes.as_bytes().to_vec()])
    };
    let parts: Vec<Stmt> = (0..45).map(|seq| part(seq, "old")).collect();
    old.transaction(&parts).await.expect("the parts");
    new.transaction(&[part(7, "new")]).await.expect("one part");

    let copied = copy_rows(&old, &new, Db::Rel).await.expect("copied");
    assert_eq!(copied, 44);
    assert_eq!(copy_rows(&old, &new, Db::Rel).await.expect("again"), 0);
    assert_eq!(counts(&new, &["release_blobs"]).await, [45]);
    let sql = "select bytes from release_blobs where seq = 7";
    let seven = new.query(sql, vec![]).await.expect("part 7");
    let bytes = seven.first().expect("a row").bytes("bytes");
    assert_eq!(bytes.expect("bytes"), b"new");

    let gone = drop_tables(&old, &new, Db::Rel).await.expect("dropped");
    assert_eq!(gone, 45);
    let left = old.query("select version from release_blobs", vec![]).await;
    assert!(left.is_err(), "an old azctl hears that there is no table");
    // the run was cut off after that: the next one finds no table any more
    assert_eq!(copy_rows(&old, &new, Db::Rel).await.expect("again"), 0);
    assert_eq!(drop_tables(&old, &new, Db::Rel).await.expect("again"), 0);
    assert_eq!(counts(&new, &["release_blobs"]).await, [45]);
}

/// RED when the old rows go although the new place does not have them all.
#[tokio::test]
async fn a_table_with_rows_that_were_not_copied_stays() {
    let (old, new) = (empty(), empty());
    for place in [&old, &new] {
        let schema = azlin_proto::schema::alone(Db::Rel);
        place.apply_schema(schema).await.expect("the tables");
    }
    let sql = "insert into approver_sets (seq, doc, sigs) values (1, 'd', 's')";
    old.execute(sql, vec![]).await.expect("a list");
    let refused = drop_tables(&old, &new, Db::Rel)
        .await
        .expect_err("not there");
    assert!(refused.to_string().contains("approver_sets has 1 rows"));
    assert_eq!(counts(&old, &["approver_sets"]).await, [1]);
}

/// A statement that joins two databases works for as long as they lie together. This list grows when such a statement is taken apart.
#[test]
fn only_a_database_that_is_read_alone_can_move() {
    let can: Vec<Db> = Db::ALL
        .into_iter()
        .filter(|db| may_move(*db).is_ok())
        .collect();
    assert_eq!(can, [Db::Rel]);
}

/// Whoever ended the tokens has to give new ones to everybody who has one, first to azctl, which gives the others theirs.
#[test]
fn after_a_theft_azctl_gets_the_first_new_token() {
    for db in Db::ALL {
        assert_eq!(holders(db).first(), Some(&Holder::AzCtl), "{}", db.name());
    }
    assert!(holders(Db::Ctl).contains(&Holder::Watcher));
    assert!(holders(Db::Biz).contains(&Holder::PaymentsService));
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
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        let at = if url.starts_with("https://rel.test/") {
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

/// A connection for which `rel` lies at an address of its own.
fn rel_apart(ctl: &Client<Direct>, rel: &Client<Direct>) -> Client<TwoPlaces> {
    let at = TwoPlaces {
        ctl: ctl.http().clone(),
        rel: rel.http().clone(),
    };
    let place = Place::new("https://rel.test", "a token".to_string().into());
    let moved = Moved::new(BTreeMap::from([(Db::Rel, place)]));
    Client::new(at, "https://ctl.test", None).with_moved(moved)
}

/// RED when the daily backup has no release in it after `azctl db move`, or the old one that still lies at the address of `ctl`: nobody
/// would see it before the day the backup is needed.
#[tokio::test]
async fn the_backup_has_the_rows_of_a_database_that_was_moved() {
    let (ctl, rel) = (empty(), empty());
    let all = azlin_proto::schema::all();
    ctl.apply_schema(all).await.expect("every table");
    let own = azlin_proto::schema::alone(Db::Rel);
    rel.apply_schema(own).await.expect("the tables of rel");
    let part = |bytes: &str| {
        let sql =
            "insert into release_blobs (version, target, seq, bytes) values ('v1', 'x', 0, ?)";
        Stmt::new(sql, args![bytes.as_bytes().to_vec()])
    };
    ctl.transaction(&[part("old")]).await.expect("the old row");
    rel.transaction(&[part("new")]).await.expect("the new row");

    let both = rel_apart(&ctl, &rel);
    let export = read_export(&both, "trial", T0).await.expect("a backup");
    let names: Vec<String> = export.tables.iter().map(|t| t.name.clone()).collect();
    let ours: Vec<String> = azlin_proto::schema::tables().into_iter().collect();
    assert_eq!(names, ours, "every table once");
    let blobs = export.tables.iter().find(|t| t.name == "release_blobs");
    let blobs = blobs.expect("the table");
    let bytes = blobs.cols.iter().position(|c| c == "bytes").expect("bytes");
    let kept: Vec<Value> = blobs
        .rows
        .iter()
        .map(|row| Value::from_json(&row[bytes]))
        .collect();
    assert_eq!(kept, [Value::Blob(b"new".to_vec())]);

    // the move is over, and another computer does not know the new address
    drop_tables(&ctl, &rel, Db::Rel).await.expect("dropped");
    let refused = read_export(&ctl, "trial", T0).await;
    let why = refused.expect_err("a backup without the releases");
    assert!(why.to_string().contains("no table of rel."), "{why}");
    read_export(&both, "trial", T0).await.expect("still whole");
}
