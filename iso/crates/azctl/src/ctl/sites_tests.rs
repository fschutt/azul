//! `site drain`: its plan changes nothing, its run marks the site and holds its lease (REVIEW28
//! C2-12, X-AR1-7).

use azlin_proto::node_toml::{Dev, Ports};
use azlin_proto::units::{ByteSize, Days, Secs};

use super::*;
use crate::ctl::operation::OpKind;

/// `f` with an `Ops` over the stand-in database: two blocks of one node each, `b1` at site
/// `dc-a` and `b2` at site `dc-b`, both sites in `sites` and neither draining. `bucket` puts a
/// bucket `d-x` on `b1`.
fn with_sites<F, Fut>(bucket: bool, f: F)
where
    F: FnOnce(Ops) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let dir = tempfile::tempdir().unwrap();
    let vars = [(
        "AZLIN_SECRET_TRIAL_TOKEN_MASTER",
        azlin_proto::master::MasterKey::new(0, [3; 32]).entry(),
    )];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        for (block, site, slot_ip) in [
            ("b1", "dc-a", "203.0.113.10"),
            ("b2", "dc-b", "203.0.113.11"),
        ] {
            let (b, key) = ctl
                .block_create(block, &format!("http://{block}.test"), 2, 1, "local")
                .await
                .unwrap();
            ctl.client
                .execute(
                    "insert into sites(name, provider, location, profile, weight, draining, notes, created_at) values(?, 'own', null, 'p', 100, 0, null, 1)",
                    azlin_proto::args![site],
                )
                .await
                .unwrap();
            let (node, _) = ctl
                .node_add(
                    &b,
                    &key,
                    0,
                    &format!("n-{block}"),
                    &format!("{slot_ip}:7000"),
                    &format!("http://n-{block}.test"),
                    Some(slot_ip),
                    None,
                    Some("a token".into()),
                    Ports::default(),
                    Vec::new(),
                    None,
                    Dev::default(),
                )
                .await
                .unwrap();
            ctl.node_change(node.id, |row| row.site = Some(site.to_string()))
                .await
                .unwrap();
            if bucket && block == "b1" {
                ctl.bucket_create("d-x", &b, ByteSize::gib(1), false, Days::new(14))
                    .await
                    .unwrap();
            }
        }
        let ops = Ops {
            ctl,
            env: "trial".into(),
            cfg: CtlConfig::default(),
            http: crate::ctl::http::client(std::time::Duration::from_secs(2)).unwrap(),
            down_secs: Secs::new(30),
            orders: Default::default(),
        };
        f(ops).await
    });
}

async fn count(ops: &Ops, sql: &str) -> i64 {
    ops.ctl
        .client
        .query(sql, vec![])
        .await
        .unwrap()
        .first()
        .map(|r| r.i64("n"))
        .unwrap()
}

/// `site drain dc-a` with neither `--move` nor `--finish` says "plan only" and used to set the site
/// to draining first, so `bucket create` stopped placing there. Now it reads, prints and changes
/// nothing: the site is not draining, no lease row exists, no audit row says it drained.
#[test]
fn c2_12_a_drain_without_move_or_finish_is_a_plan_and_changes_nothing() {
    with_sites(true, |ops| async move {
        drain(&ops, "dc-a", false, false, false, false)
            .await
            .expect("a plan");
        assert_eq!(
            count(&ops, "select draining as n from sites where name = 'dc-a'").await,
            0,
            "the site was marked draining by a plan"
        );
        assert_eq!(count(&ops, "select count(*) as n from leases").await, 0);
        assert_eq!(
            count(
                &ops,
                "select count(*) as n from rollout_log where action like 'site-%'"
            )
            .await,
            0
        );
        // and a site that does not exist is still an error, plan or not
        assert!(drain(&ops, "dc-none", false, false, false, false)
            .await
            .is_err());
    });
}

/// A run (`--move`) marks the site draining and takes the site's lease for its length and gives it
/// back at the end; a site with no bucket to move needs no S3.
#[test]
fn x_ar1_7_a_drain_with_move_marks_the_site_and_gives_its_lease_back() {
    with_sites(false, |ops| async move {
        drain(&ops, "dc-a", true, false, false, true)
            .await
            .expect("a run");
        assert_eq!(
            count(&ops, "select draining as n from sites where name = 'dc-a'").await,
            1
        );
        assert_eq!(
            count(&ops, "select count(*) as n from leases").await,
            0,
            "the run gave its lease back"
        );
        // the other site is not touched
        assert_eq!(
            count(&ops, "select draining as n from sites where name = 'dc-b'").await,
            0
        );
    });
}

/// A second drain of the site another run is draining is refused before it marks or moves
/// anything.
#[test]
fn x_ar1_7_a_second_drain_of_one_site_is_refused_before_it_changes_anything() {
    with_sites(false, |ops| async move {
        let first = Operation::begin(&ops.ctl, OpKind::SiteDrain, "dc-a")
            .await
            .expect("the first run");
        let e = drain(&ops, "dc-a", true, false, false, true)
            .await
            .expect_err("a second run");
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        assert_eq!(
            count(&ops, "select draining as n from sites where name = 'dc-a'").await,
            0,
            "the refused run marked the site"
        );
        // another site is another lease
        drain(&ops, "dc-b", true, false, false, true)
            .await
            .expect("another site");
        first.end().await;
    });
}

/// The plan's destination is the best block outside the site, found without the site being marked:
/// its own blocks are left out by id.
#[test]
fn c2_12_the_destination_is_the_best_block_outside_the_site_without_the_flag() {
    with_sites(false, |ops| async move {
        let ps = placements(&ops).await.unwrap();
        let id = |name: &str| ps.iter().find(|p| p.block.name == name).unwrap().block.id;
        let (b1, b2) = (id("b1"), id("b2"));
        assert_eq!(
            best_block(&ps, &[b1]).map(|p| p.block.name.as_str()),
            Some("b2")
        );
        assert_eq!(
            best_block(&ps, &[b2]).map(|p| p.block.name.as_str()),
            Some("b1")
        );
        assert!(best_block(&ps, &[b1, b2]).is_none(), "nothing outside");
    });
}

/// REVIEW28 WO-6 (M9): `site drain` answers with an action document. Its plan - the bare command,
/// or `--dry-run` with whatever else - names the buckets that would move and where, marks nothing
/// and holds no lease; a plan of `--finish` alone lists no move; the run's result names the site
/// and what moved, what was finished and what failed.
#[test]
fn m9_site_drain_plans_under_dry_run_and_names_its_result() {
    with_sites(true, |ops| async move {
        // bare, then --move --dry-run, then --move --finish --dry-run: three plans
        for (mv, finish, dry_run) in [
            (false, false, false),
            (true, false, true),
            (true, true, true),
        ] {
            let plan = drain(&ops, "dc-a", mv, finish, dry_run, false)
                .await
                .expect("a plan");
            assert!(
                plan.dry_run && !plan.done && plan.result.is_null(),
                "{plan:?}"
            );
            assert_eq!(plan.action, "site drain");
            assert!(plan.is_destructive(), "a bucket moves: {plan:?}");
            assert_eq!(plan.targets()[0].kind, target::TargetKind::Bucket);
            assert!(
                plan.targets()[0].words.contains("d-x") && plan.targets()[0].words.contains("b2")
            );
            assert_eq!(plan.details["site"], "dc-a");
            assert_eq!(plan.details["blocks"], json!(["b1"]));
            assert_eq!(plan.details["moves"][0]["bucket"], "d-x");
            assert_eq!(plan.details["moves"][0]["to"], "b2");
            assert_eq!(
                count(&ops, "select draining as n from sites where name = 'dc-a'").await,
                0,
                "{mv} {finish} {dry_run}: a plan marked the site"
            );
            assert_eq!(count(&ops, "select count(*) as n from leases").await, 0);
        }
        // the bare plan says what each flag would do
        let bare = drain(&ops, "dc-a", false, false, false, false)
            .await
            .unwrap();
        assert!(
            bare.summary.contains("--move") && bare.summary.contains("--finish"),
            "{}",
            bare.summary
        );
        assert!(
            bare.steps
                .iter()
                .any(|s| s.starts_with("with --move: move bucket d-x")),
            "{:?}",
            bare.steps
        );
        // --finish alone: no move is listed, and with nothing to finish nothing is destroyed
        let finish = drain(&ops, "dc-a", false, true, true, false).await.unwrap();
        assert!(
            !finish.steps.iter().any(|s| s.contains("move bucket")),
            "{:?}",
            finish.steps
        );
        assert!(
            !finish.is_destructive() && finish.targets().is_empty(),
            "{finish:?}"
        );
        // a site no bucket is on: nothing to move, a plan that is no destruction
        let empty = drain(&ops, "dc-b", true, false, true, false).await.unwrap();
        assert!(
            !empty.is_destructive() && empty.targets().is_empty(),
            "{empty:?}"
        );
        assert_eq!(empty.details["moves"], json!([]));
    });
    // the run's result
    with_sites(false, |ops| async move {
        let run = drain(&ops, "dc-a", true, false, false, true)
            .await
            .expect("a run");
        assert!(run.done && !run.dry_run, "{run:?}");
        assert_eq!(
            run.result,
            json!({"site": "dc-a", "moved": [], "finished": [], "failed": []})
        );
        assert!(!run.degraded);
    });
}
