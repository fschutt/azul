//! X-DELTA-SCHEMA-MONEY2-22 (REVIEW28 B2-7): what azctl ages or orders of a node's reports is the
//! control database's receipt of the row (`received_at`, [`azlin_proto::watcher::SEEN_AT`]), not the
//! node's own stamp. A node whose clock is hours off showed a stale or future-stamped "newest"
//! row, a feed that missed its current events and a report that counted events of the wrong day.
//! Each test is a node whose clock disagrees with the database's, through the function the command
//! calls.

use super::*;

const DAYS_10: i64 = 10 * 86_400;

fn ops_of(ctl: Ctl) -> Ops {
    Ops {
        ctl,
        env: "trial".into(),
        cfg: crate::ctl::config::CtlConfig::default(),
        http: crate::ctl::testing::http_client(),
        down_secs: azlin_proto::units::Secs::new(30),
        orders: Default::default(),
    }
}

/// A `node_events` row the node stamped `at` and the database received at `seen`.
async fn event(ctl: &Ctl, kind: &str, level: &str, at: i64, seen: Option<i64>, count: i64) {
    ctl.client
        .execute(
            "insert into node_events(node_id, at, level, kind, message, count, received_at) values(1, ?, ?, ?, 'm', ?, ?)",
            azlin_proto::args![at, level, kind, count, seen],
        )
        .await
        .unwrap();
}

/// The events feed windows and orders by the receipt: an event of a node whose clock runs ahead
/// (`at` now, received ten days ago) is not recent, one of a node whose clock runs behind (`at` ten
/// days ago, received a minute ago) is, and two that arrived in the opposite order to their stamps
/// come in the order they arrived. By `at` the feed missed the behind node's current events and
/// showed the ahead node's old one.
#[test]
fn x_delta_schema_money2_22_the_events_feed_windows_and_orders_by_the_receipt() {
    let dir = tempfile::tempdir().unwrap();
    crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let t = now();
        event(&ctl, "ahead", "error", t, Some(t - DAYS_10), 1).await;
        event(&ctl, "behind", "error", t - DAYS_10, Some(t - 100), 1).await;
        event(&ctl, "x", "error", t - 10, Some(t - 20), 1).await;
        event(&ctl, "y", "error", t - 30, Some(t - 10), 1).await;
        let ops = ops_of(ctl);
        let (events, _, _) = ops
            .events_after(&[], t - 3600, 0, None, None)
            .await
            .expect("the feed");
        let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(
            kinds,
            ["behind", "x", "y"],
            "by the receipt: the ahead node's old event is out, the behind node's current one is in, arrival order"
        );
    });
}

/// The daily report counts the errors of yesterday and the repairs of the last day by the receipt:
/// an error the database received yesterday counts even when its node stamped it a month ago, and
/// one the node stamped yesterday that the database received ten days ago does not (it is not
/// yesterday's); the same for `repair_finished` in the last day.
#[test]
fn x_delta_schema_money2_22_the_daily_report_counts_by_the_receipt() {
    let dir = tempfile::tempdir().unwrap();
    crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let t = now();
        let yesterday_noon = t - (t % 86_400) - 43_200;
        // yesterday by the database's clock (count 3), the node's clock a month behind
        event(
            &ctl,
            "kx",
            "error",
            t - 30 * 86_400,
            Some(yesterday_noon),
            3,
        )
        .await;
        // yesterday by the node's clock (count 5), received ten days ago
        event(&ctl, "kx", "error", yesterday_noon, Some(t - DAYS_10), 5).await;
        // repairs finished in the last day: two the database received a minute ago (their nodes'
        // clocks ten days behind), one the node stamped now and the database received ten days ago
        event(
            &ctl,
            "repair_finished",
            "info",
            t - DAYS_10,
            Some(t - 60),
            1,
        )
        .await;
        event(
            &ctl,
            "repair_finished",
            "info",
            t - DAYS_10 - 1,
            Some(t - 61),
            1,
        )
        .await;
        event(&ctl, "repair_finished", "info", t, Some(t - DAYS_10), 1).await;
        // a disk whose pending sectors grew in the order the database received its rows (0, then
        // 5), the node's clock stepping back between them: by the node's stamps the series read 5,
        // then 0
        let row = "insert into disk_health(node_id, disk, at, healthy, reallocated, pending, received_at) values(1, 'sdz', ?, 1, 0, ?, ?)";
        ctl.client
            .execute(row, azlin_proto::args![t - 100, 5i64, t - 50])
            .await
            .unwrap();
        ctl.client
            .execute(row, azlin_proto::args![t - 50, 0i64, t - 100])
            .await
            .unwrap();
        let doc = ops_of(ctl).report_doc().await.expect("the report");
        let kx: Vec<i64> = doc
            .errors
            .iter()
            .filter(|e| e.kind == "kx")
            .map(|e| e.count)
            .collect();
        assert_eq!(
            kx,
            [3],
            "yesterday's errors by the receipt: {:?}",
            doc.errors
        );
        assert_eq!(
            doc.repairs_finished, 2,
            "the repairs of the last day by the receipt"
        );
        let worse: Vec<(i64, i64)> = doc
            .disks_worsening
            .iter()
            .filter(|d| d.disk == "sdz")
            .map(|d| (d.pending_from, d.pending_to))
            .collect();
        assert_eq!(
            worse,
            [(0, 5)],
            "the series in the order the rows were received: {:?}",
            doc.disks_worsening
        );
    });
}

/// `disks` shows the row the control database received last for each disk, not the one its node
/// stamped latest: a node whose clock is a day ahead sent a row that stayed the "latest" for ever.
#[test]
fn x_delta_schema_money2_22_disks_shows_the_row_received_last() {
    let dir = tempfile::tempdir().unwrap();
    crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let t = now();
        let row = "insert into disk_health(node_id, disk, at, healthy, reallocated, pending, temp_c, power_on_hours, io_errors, received_at) values(1, 'sda', ?, 1, 0, ?, 30, 100, 0, ?)";
        // the node's clock a day ahead: stamped latest, received two days ago
        ctl.client
            .execute(row, azlin_proto::args![t + 86_400, 7i64, t - 2 * 86_400])
            .await
            .unwrap();
        // the newest by the receipt: stamped a day ago, received a minute ago
        ctl.client
            .execute(row, azlin_proto::args![t - 86_400, 0i64, t - 60])
            .await
            .unwrap();
        let doc = ops_of(ctl).disks_doc().await.expect("disks");
        assert_eq!(doc.disks.len(), 1, "{:?}", doc.disks);
        assert_eq!(
            doc.disks[0].pending,
            Some(0),
            "the row received last: {:?}",
            doc.disks
        );
    });
}

/// `trace` lists a request's events in the order the database received them.
#[test]
fn x_delta_schema_money2_22_trace_orders_by_the_receipt() {
    let dir = tempfile::tempdir().unwrap();
    crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let t = now();
        let row = "insert into node_events(node_id, at, level, kind, message, count, received_at) values(1, ?, 'info', ?, 'req n1-abc', 1, ?)";
        // stamped later, received first
        ctl.client
            .execute(row, azlin_proto::args![t - 10, "first", t - 100])
            .await
            .unwrap();
        ctl.client
            .execute(row, azlin_proto::args![t - 50, "second", t - 20])
            .await
            .unwrap();
        let doc = ops_of(ctl).trace_doc("n1-abc").await.expect("the trace");
        let kinds: Vec<&str> = doc.events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["first", "second"], "{:?}", doc.events);
    });
}
