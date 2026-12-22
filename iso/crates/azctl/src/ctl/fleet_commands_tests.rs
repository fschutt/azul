//! The four commands that returned nothing but text answer with an action document (REVIEW28 WO-6,
//! M9): a plan under `--dry-run` that changes nothing, and a result that names what was done. The
//! pure parts of the documents here; `node reset` and `node rescue` through the provider
//! recordings in `target_tests.rs`, `site drain` in `sites_tests.rs`, `bucket move` against the
//! stand-in blocks in `rf5_tests.rs`.

use super::*;

/// The run's document of a move names the bucket, both blocks and what the passes carried; it is
/// a destructive action and says what it acted on, as the plan did.
#[test]
fn m9_a_finished_bucket_move_names_its_bucket_blocks_and_counts() {
    let a = move_result(
        "d-x",
        "b2",
        MoveDone::Moved {
            from: "b1".into(),
            to: "b2".into(),
            objects: 12,
            bytes: 3_456,
            deleted: 1,
        },
    );
    assert!(a.is_destructive() && a.done && !a.dry_run);
    assert_eq!(a.targets().len(), 1);
    assert_eq!(a.targets()[0].kind, TargetKind::Bucket);
    assert!(a.targets()[0].words.contains("b1") && a.targets()[0].words.contains("b2"));
    assert_eq!(
        a.result,
        json!({"bucket": "d-x", "from": "b1", "to": "b2", "objects": 12, "bytes": 3_456, "deleted": 1})
    );
    assert_eq!(a.action, "bucket move");
}

/// A run that only ran the sweep a switched move had pending answers with that, not with a move
/// it did not make.
#[test]
fn m9_a_bucket_move_that_only_ran_a_pending_sweep_says_so() {
    let a = move_result("d-x", "b2", MoveDone::Swept);
    assert!(a.summary.contains("sweep"), "{}", a.summary);
    assert_eq!(a.result["objects"], 0);
    assert!(a.result["from"].is_null());
}

/// The finish names the old copy that went and the objects deleted; a plan of it is the same
/// action, dry.
#[test]
fn m9_a_bucket_move_finish_names_the_old_copy_it_acts_on() {
    let plan = finish_action("d-x", "b2", true);
    assert!(plan.dry_run && plan.is_destructive() && !plan.done);
    assert_eq!(plan.targets()[0].kind, TargetKind::Bucket);
    assert!(plan.targets()[0].words.contains("old copy") && plan.targets()[0].words.contains("b2"));
    let mut run = finish_action("d-x", "b2", false);
    run.finish(json!({"bucket": "d-x", "old_block": "b2", "deleted_objects": 5}));
    assert!(run.done);
    assert_eq!(run.result["deleted_objects"], 5);
}

/// The steps of a move are the six the run takes, in order, with the freeze the environment
/// sets and the days the old copy stays.
#[test]
fn m9_the_steps_of_a_bucket_move_are_the_runs_in_order() {
    let steps = move_steps("d-x", "b1", "b2", "trial", Days::new(14));
    assert_eq!(steps.len(), 6, "{steps:?}");
    let at = |needle: &str| {
        steps
            .iter()
            .position(|s| s.contains(needle))
            .unwrap_or_else(|| panic!("no step with {needle:?}: {steps:?}"))
    };
    assert!(at("reads a move's entries") < at("in passes"));
    assert!(at("in passes") < at("pause writes"));
    assert!(at("pause writes") < at("switch the bucket's row"));
    assert!(at("switch the bucket's row") < at("sweep the writes"));
    assert!(at("sweep the writes") < at("14 days"));
    assert!(steps[2].contains(&format!("{} s", freeze_secs("trial"))));
    assert!(steps[5].contains("--to b2 --finish"), "{}", steps[5]);
}

/// X-DELTA-OPS-CMD-1: a sweep that is done deletes its freeze knob by compare-and-delete. It
/// deleted it by its key, so a sweep that outlived a `--finish` took the knob of a NEWER move of
/// the same bucket with it (the newer move's writers then ran unfrozen). The knob of another move
/// stays; its own goes.
#[test]
fn x_delta_ops_cmd_1_a_done_sweep_deletes_its_own_freeze_knob_and_not_a_newer_moves() {
    let dir = tempfile::tempdir().unwrap();
    super::super::schema::tests::with_db(dir.path(), "trial", |ctl| async move {
        ctl.apply_schema().await.unwrap();
        let knob = azlin_proto::control::bucket_freeze_key("d-x");
        let held = || async {
            ctl.client
                .query(
                    "select value from node_config where key = ?",
                    args![knob.clone()],
                )
                .await
                .unwrap()
                .first()
                .map(|r| r.str("value"))
        };
        // a newer move of the bucket froze it again: block 3, at 2000
        let newer = azlin_proto::control::bucket_freeze_value(3, 2000);
        ctl.client
            .execute(
                "insert into node_config(key, value) values(?, ?)",
                args![knob.clone(), newer.clone()],
            )
            .await
            .unwrap();
        // the old sweep (block 1, frozen at 1000) finishes: the newer move's knob stays
        end_sweep(&ctl, &knob, 1, 1000).await.unwrap();
        assert_eq!(held().await.as_deref(), Some(newer.as_str()));
        // the newer move's own sweep finishes: its knob goes
        end_sweep(&ctl, &knob, 3, 2000).await.unwrap();
        assert_eq!(held().await, None);
    });
}
