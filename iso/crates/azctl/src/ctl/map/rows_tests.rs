//! Somebody writes rows into `cluster_maps` that are no maps. The commands go on with the newest map, and `azctl map drop-rows` takes the
//! rows away without ever taking a map away.

use azlin_proto::args;
use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::rows::POLL_ROWS;
use azlin_proto::placement::sign::MapRow;

use super::super::super::control::Ctl;
use super::super::super::map_tests::with_a_published_epoch;
use super::super::{self as map, map_key, Draft, Published};
use super::drop_rows;

const T0: i64 = 1_790_000_000;

/// A row that no map key has signed.
fn no_map(epoch: u64) -> MapRow {
    MapRow {
        cluster: "eu1".into(),
        epoch,
        body: "{}".into(),
        hash: "h".into(),
        key_gen: 0,
        sig: String::new(),
        created_at: T0,
    }
}

async fn numbers(ctl: &Ctl) -> Vec<i64> {
    let sql = "select epoch from cluster_maps order by epoch";
    let rows = ctl.client.query(sql, vec![]).await.unwrap();
    rows.iter().map(|row| row.i64("epoch")).collect()
}

async fn published(ctl: &Ctl) -> ClusterMap {
    match map::look(ctl, "trial", "eu1").await.unwrap() {
        Published::Map(both) => both.1,
        other => panic!("no map: {other:?}"),
    }
}

/// `azctl map apply --dry-run` for another name of the operator, on the published map.
async fn plan(ctl: &Ctl, on: &ClusterMap) -> String {
    let mut draft = Draft::on(on, T0);
    draft.map.operator = "Nord".into();
    map::save_draft("trial", &draft).unwrap();
    let plan = map::apply(ctl, "trial", "eu1", 1, true, true, false, None).await;
    plan.map_or_else(|e| format!("{e:#}"), |a| a.summary)
}

fn copies() -> usize {
    let files = std::fs::read_dir(map::records_dir("trial")).unwrap();
    let names = files.map(|file| file.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.contains("-dropped-")).count()
}

/// One row with the number 900 stopped every command that reads the map. Now each goes on with map 1. A row with the number of the next
/// map is in the way of that map alone, and the answer names the command that takes it away.
#[test]
fn one_bad_row_on_top_does_not_stop_a_map_command() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        map::publish(&ctl, &no_map(900)).await.unwrap();
        assert_eq!(published(&ctl).await, first);
        let (draft, _) = map::draft(&ctl, "trial", "eu1").await.unwrap();
        assert_eq!(draft.base_epoch, 1);
        let said = plan(&ctl, &first).await;
        assert!(!said.contains("drop-rows"), "{said}");

        // two pages of them, and one has the number 2
        for epoch in 2..=2 * POLL_ROWS as u64 {
            map::publish(&ctl, &no_map(epoch)).await.unwrap();
        }
        assert_eq!(published(&ctl).await, first);
        let said = plan(&ctl, &first).await;
        assert!(said.contains("the number 2 already"), "{said}");
        assert!(said.contains("azctl map drop-rows"), "{said}");

        drop_rows(&ctl, "trial", "eu1", true, false).await.unwrap();
        assert_eq!(numbers(&ctl).await, [1]);
        let said = plan(&ctl, &first).await;
        assert!(!said.contains("drop-rows"), "{said}");
    });
}

/// No row of the cluster is a map. That is no cluster without a map: the answer is an error that names the rows.
#[test]
fn a_cluster_with_nothing_but_bad_rows_is_not_a_cluster_without_a_map() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, _| async move {
        let row = MapRow {
            cluster: "us1".into(),
            ..no_map(4)
        };
        map::publish(&ctl, &row).await.unwrap();
        let why = map::look(&ctl, "trial", "us1").await.expect_err("no map");
        let why = format!("{why:#}");
        assert!(why.contains("number 4: the row is not signed"), "{why}");
        assert!(why.contains("azctl map drop-rows --cluster us1"), "{why}");
    });
}

/// A dry run changes nothing, a run leaves every map and a copy of each row, and with no such row there is nothing to do.
#[test]
fn drop_rows_takes_no_map_away() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map_key("trial").unwrap();
        let second = first.successor(T0);
        map::publish(&ctl, &key.sign(&second).unwrap())
            .await
            .unwrap();
        for epoch in [3, 7] {
            map::publish(&ctl, &no_map(epoch)).await.unwrap();
        }
        let plan = drop_rows(&ctl, "trial", "eu1", true, true).await.unwrap();
        assert_eq!(plan.targets().len(), 2);
        assert_eq!(numbers(&ctl).await, [1, 2, 3, 7]);

        drop_rows(&ctl, "trial", "eu1", true, false).await.unwrap();
        assert_eq!(numbers(&ctl).await, [1, 2]);
        assert_eq!(copies(), 2);
        assert_eq!(published(&ctl).await, second);
        let why = drop_rows(&ctl, "trial", "eu1", true, false).await;
        let why = format!("{:#}", why.expect_err("no row is left to take away"));
        assert!(why.contains("none to take away"), "{why}");
    });
}

/// Somebody damages the signature of map 2, which a server holds. The row looks like one that is no map, but the map is real. A computer
/// without a copy of it leaves the row alone. One with a copy takes the row away and publishes the map again.
#[test]
fn a_damaged_row_of_a_map_that_a_server_holds_is_dropped_only_with_a_good_copy() {
    let dir = tempfile::tempdir().unwrap();
    with_a_published_epoch(dir.path(), |ctl, first| async move {
        let key = map_key("trial").unwrap();
        let second = first.successor(T0);
        let row = key.sign(&second).unwrap();
        let damaged = MapRow {
            sig: String::new(),
            ..row.clone()
        };
        map::publish(&ctl, &damaged).await.unwrap();
        let now = azlin_proto::control::DB_NOW_SQL;
        ctl.client
            .execute(
                &format!("insert into node_status (node_id, received_at, reported_at, map_epoch, map_hash) values (7, {now}, {now}, 2, ?)"),
                args![row.hash.as_str()],
            )
            .await
            .unwrap();
        let why = drop_rows(&ctl, "trial", "eu1", true, false).await;
        let why = format!("{:#}", why.expect_err("server 7 holds this map"));
        assert!(why.contains("server 7"), "{why}");
        assert_eq!(numbers(&ctl).await, [1, 2]);

        map::keep_record("trial", &row).unwrap();
        drop_rows(&ctl, "trial", "eu1", true, false).await.unwrap();
        assert_eq!(numbers(&ctl).await, [1]);
        let said = plan(&ctl, &first).await;
        assert!(said.contains("published again"), "{said}");
        assert_eq!(published(&ctl).await, second);
    });
}
