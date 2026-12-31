//! `reports decide`: the order to block the link comes before the decision.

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

const LINK: &str = "abcdefghijkl";

fn to_block() -> Verdict {
    Verdict::Block {
        account: Some("0a".repeat(16).parse().expect("an account")),
        cluster: crate::ctl::map::DEFAULT_CLUSTER.to_string(),
    }
}

/// One open report about the public link [`LINK`], in the database of `ctl`.
async fn with_report(ctl: Ctl) -> Ops {
    let sql = "insert into reports(id, received_at, url, reason, category) values(1, 1, ?, 'copyright', 'copyright')";
    let url = format!("https://s3.example.test/l/{LINK}");
    ctl.client.execute(sql, args![url]).await.unwrap();
    Ops {
        ctl,
        env: "trial".into(),
        cfg: CtlConfig::default(),
        http: azinit::util::http::build_client(Duration::from_secs(30)),
        down_secs: azlin_proto::units::Secs::new(120),
    }
}

async fn orders(ops: &Ops) -> usize {
    let sql = "select text from account_orders";
    ops.ctl
        .client
        .query(sql, vec![])
        .await
        .unwrap()
        .iter()
        .count()
}

/// This computer has no map key, so it cannot order the storage to block the link. The report stays on the list of open ones, and the
/// operator decides again. RED when the decision is written first: then the link stays open, and nobody looks at it again.
#[test]
fn c1_9_a_decision_whose_block_failed_leaves_the_report_open() {
    let dir = tempfile::tempdir().unwrap();
    crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let ops = with_report(ctl).await;
        ops.report_decide(1, "unlawful", &to_block(), true, false)
            .await
            .expect_err("no map key to sign the order with");
        assert_eq!(status_of(&ops).await, "open");
        assert_eq!(orders(&ops).await, 0);
    });
}

/// The plan changes nothing. Then the link is ordered blocked, and the report leaves the list.
#[test]
fn a_reported_link_is_ordered_blocked_and_the_decision_is_written_down() {
    let dir = tempfile::tempdir().unwrap();
    crate::ctl::map_tests::with_a_published_epoch(dir.path(), |ctl, _| async move {
        let ops = with_report(ctl).await;
        let plan = ops.report_decide(1, "unlawful", &to_block(), true, true);
        let plan = plan.await.expect("a plan");
        assert!(plan.is_destructive() && !plan.done);
        assert_eq!(
            (status_of(&ops).await.as_str(), orders(&ops).await),
            ("open", 0)
        );
        let done = ops.report_decide(1, "unlawful", &to_block(), true, false);
        let done = done.await.expect("decided");
        assert_eq!(done.result["status"], "actioned");
        assert_eq!(
            (status_of(&ops).await.as_str(), orders(&ops).await),
            ("actioned", 1)
        );
    });
}

/// A decision without a block orders nothing.
#[test]
fn c1_9_a_decision_without_a_block_records_the_rejection() {
    let dir = tempfile::tempdir().unwrap();
    crate::ctl::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let ops = with_report(ctl).await;
        let a = ops.report_decide(1, "lawful", &Verdict::Reject, true, false);
        assert_eq!(a.await.expect("decided").result["status"], "rejected");
        assert_eq!(
            (status_of(&ops).await.as_str(), orders(&ops).await),
            ("rejected", 0)
        );
    });
}
