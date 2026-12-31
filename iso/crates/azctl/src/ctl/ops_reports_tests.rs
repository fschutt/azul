//! `reports decide` (REVIEW28 C1-9): the decision and the block are one write.

use super::*;

/// X-DELTA-NODE8-8: `azctl watch --json` carries each problem's kind and whether the dead-man would hear "fine" (no
/// blind problem): a script or the GUI reading a run with one blind line and two notes can tell which line made the
/// watcher ping `/fail`.
#[test]
fn x_delta_node8_8_the_watch_document_carries_each_problems_kind_and_whether_the_run_is_healthy() {
    use azlin_proto::alerts::Problem;
    let blind = watcher::Outcome {
        problems: vec![
            Problem::of("payment_events", "payment_events: no such table"),
            Problem::note("node 2: it reports no list of failed disks"),
            Problem::note("node 3: its conditions do not read"),
        ],
        ..Default::default()
    };
    let doc = watch_doc(&blind);
    assert_eq!(
        doc["problems"],
        json!([
            {"kind": "blind", "text": "payment_events: no such table"},
            {"kind": "note", "text": "node 2: it reports no list of failed disks"},
            {"kind": "note", "text": "node 3: its conditions do not read"},
        ])
    );
    assert_eq!(
        doc["healthy"], false,
        "a blind line: the watcher pings /fail"
    );
    let notes = watcher::Outcome {
        problems: vec![Problem::note("node 2: it reports no list of failed disks")],
        ..Default::default()
    };
    assert_eq!(watch_doc(&notes)["healthy"], true, "a note is no /fail");
    assert_eq!(
        watch_doc(&watcher::Outcome::default())["problems"],
        json!([])
    );
}

/// A trial control database with one open report on the public link `lnk1`.
fn with_report<F, Fut>(f: F)
where
    F: FnOnce(Ops) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let dir = tempfile::tempdir().unwrap();
    crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.client
            .apply_schema(crate::ctl::control::SCHEMA_SQL)
            .await
            .unwrap();
        ctl.client
            .execute(
                "insert into public_links(id, bucket, object_key, created_at) values('lnk1', 'bkt', 'a/b.txt', 1)",
                vec![],
            )
            .await
            .unwrap();
        ctl.client
            .execute(
                "insert into reports(id, received_at, url, reason, category) values(1, 1, 'https://s3.example.test/l/lnk1', 'copyright', 'copyright')",
                vec![],
            )
            .await
            .unwrap();
        f(Ops {
            ctl,
            env: "trial".into(),
            cfg: Default::default(),
            http: azinit::util::http::build_client(std::time::Duration::from_secs(30)),
            down_secs: azlin_proto::units::Secs::new(120),
            orders: Default::default(),
        })
        .await;
    });
}

async fn status_of(ops: &Ops) -> String {
    ops.ctl
        .client
        .query("select status from reports where id = 1", vec![])
        .await
        .unwrap()
        .first()
        .map(|r| r.str("status"))
        .unwrap_or_default()
}

/// The block could not be made (no token master in this run's key store): the report stays open
/// and its link unblocked, where the decision was written first and the report left the open list
/// with the link reachable. The operator has the report in front of them to decide again.
#[test]
fn c1_9_a_decision_whose_block_failed_leaves_the_report_open() {
    with_report(|ops| async move {
        let e = ops
            .report_decide(1, "unlawful", true, false)
            .await
            .expect_err("no token master to sign the block with");
        assert_eq!(
            crate::ctl::out::kind_of(&e),
            crate::ctl::out::NOT_CONFIGURED,
            "{e:#}"
        );
        assert_eq!(
            status_of(&ops).await,
            "open",
            "the report left the open list"
        );
        let blocks = ops
            .ctl
            .client
            .query("select count(*) as n from link_blocks", vec![])
            .await
            .unwrap();
        assert_eq!(blocks.first().map(|r| r.i64("n")), Some(0));
    });
}

/// A decision without a block is one statement and records the status.
#[test]
fn c1_9_a_decision_without_a_block_records_the_rejection() {
    with_report(|ops| async move {
        let a = ops
            .report_decide(1, "lawful", false, false)
            .await
            .expect("decided");
        assert_eq!(a.result["status"], "rejected");
        assert_eq!(status_of(&ops).await, "rejected");
    });
}
