//! A long run holds a lease and a destructive step takes the proof of it (ARCH28 RF22, AR1-1;
//! REVIEW28 C1-1, X-AR1-7).

use azlin_proto::args;
use azlin_proto::hrana::Check;
use azlin_proto::pins::gate::{self, Gate, Needle, Root};
use azlin_proto::pins::source::{lex, Tok};
use azlin_proto::units::Secs;

use super::*;

fn token_master() -> azlin_proto::master::MasterKey {
    azlin_proto::master::MasterKey::new(0, [3; 32])
}

/// `f` with the stand-in database (the control schema applied) and a trial environment's keychain.
fn with_db<F, Fut>(f: F)
where
    F: FnOnce(Ctl) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let dir = tempfile::tempdir().unwrap();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", token_master().entry())];
    super::super::schema::tests::with_db_vars(dir.path(), "trial", &vars, |ctl| async move {
        ctl.apply_schema().await.unwrap();
        f(ctl).await
    });
}

async fn exec(ctl: &Ctl, sql: &str) {
    ctl.client.execute(sql, vec![]).await.unwrap();
}

/// One run per kind and target: a second `begin` of the same is refused, naming the holder, a
/// run of another target or another kind is not, and the lease is free again once the first ended.
#[test]
fn x_ar1_7_one_run_per_kind_and_target_holds_the_lease() {
    with_db(|ctl| async move {
        let first = Operation::begin(&ctl, OpKind::NodeProvision, "n7")
            .await
            .expect("the first run");
        assert_eq!(first.name(), "node-provision:n7");
        let e = Operation::begin(&ctl, OpKind::NodeProvision, "n7")
            .await
            .expect_err("a second run of the same node");
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        assert_eq!(
            crate::ctl::out::kind_of(&e),
            crate::ctl::out::REFUSED,
            "{e:#}"
        );
        let other_node = Operation::begin(&ctl, OpKind::NodeProvision, "n8")
            .await
            .expect("another node");
        let other_kind = Operation::begin(&ctl, OpKind::SiteDrain, "n7")
            .await
            .expect("another kind of run");
        other_node.end().await;
        other_kind.end().await;
        first.end().await;
        let again = Operation::begin(&ctl, OpKind::NodeProvision, "n7")
            .await
            .expect("free again once the first ended");
        again.end().await;
    });
}

/// A plan holds nothing; a lease is named by its kind and its target.
#[test]
fn a_plan_holds_no_lease_and_a_lease_is_named_by_its_kind_and_target() {
    with_db(|ctl| async move {
        // a plan runs under no lease: the nested run of a row's command (`command_spec::within`) is
        // handed an admission without one
        crate::ctl::command_spec::within(&ctl, "node replace", "n1", true, |admitted| async move {
            assert!(admitted.op().is_none(), "a plan holds a lease");
            Ok(())
        })
        .await
        .unwrap();
        let rows = ctl
            .client
            .query("select 1 from leases", vec![])
            .await
            .unwrap();
        assert!(rows.is_empty(), "a plan wrote a lease row");
        assert_eq!(OpKind::BucketMove.lease_for("d-x"), "bucket-move:d-x");
        assert_eq!(OpKind::NodeProvision.lease_for("n7"), "node-provision:n7");
    });
}

/// A run stopped for as long as its lease lasts (the computer slept) is lost though no renewal has
/// said so, and a run that was renewed a moment ago is not. The monotonic timer of the renewal does
/// not count a suspend: the stall is judged on the wall clock.
#[test]
fn c1_1_a_run_stopped_for_the_length_of_its_lease_is_lost_before_its_renewal_says_so() {
    with_db(|ctl| async move {
        let op = Operation::begin(&ctl, OpKind::BucketMove, "d-x")
            .await
            .unwrap();
        assert!(op.still().is_ok());
        op.stalled_for_test(Secs::new(OpKind::BucketMove.ttl().get() - 60));
        assert!(op.still().is_ok(), "a minute inside the lease");
        op.stalled_for_test(OpKind::BucketMove.ttl());
        assert!(
            matches!(op.still(), Err(Lost::Stalled(_))),
            "{:?}",
            op.still()
        );
        // the loop's boundary asks the lease and the cancel flag at once (`checkpoint`; the lease
        // alone is no boundary any more: a Stop must be seen at the next step too)
        let e = super::checkpoint(Some(&op)).expect_err("the loop's boundary");
        assert!(format!("{e:#}").contains("stopped for longer"), "{e:#}");
        op.end().await;
    });
}

/// RF22/RF31: the boundary between two steps asks both questions at once - is the lease still this
/// run's, was the run told to stop - through the function the step loops call
/// (`operation::checkpoint`, with a lease or, for a plan, without one). The old boundary asked the
/// first only, so a cancelled change went on to its next destructive step.
#[test]
fn rf31_the_boundary_between_two_steps_asks_for_the_lease_and_for_the_cancel() {
    with_db(|ctl| async move {
        let op = Operation::begin(&ctl, OpKind::NodeProvision, "n7")
            .await
            .unwrap();
        super::checkpoint(Some(&op)).expect("a run that holds its lease and goes on");
        super::checkpoint(None).expect("a plan that goes on");
        // the lease lost: the loss, in words (the question that was asked before)
        op.stalled_for_test(OpKind::NodeProvision.ttl());
        let e = super::checkpoint(Some(&op)).expect_err("a stalled run");
        assert!(format!("{e:#}").contains("stopped for longer"), "{e:#}");
        // the cancel: a run that holds its lease and was told to stop, and a plan
        op.stalled_for_test(Secs::new(0));
        let io = crate::Io::new(std::io::sink(), std::io::sink());
        io.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        let (_run, entered) = crate::ctx::begin(io);
        let e = super::checkpoint(Some(&op)).expect_err("a cancelled run");
        assert!(format!("{e:#}").contains("cancelled"), "{e:#}");
        assert!(super::checkpoint(None).is_err(), "a plan stops too");
        drop(entered);
        op.end().await;
    });
}

/// `own` is the database's answer, not the flag a task sets: another run took the lease while
/// this one's flag still says it holds it, and the proof is refused; the same run's proof holds.
#[test]
fn c1_1_the_proof_of_a_destructive_step_is_the_lease_row_not_the_flag() {
    with_db(|ctl| async move {
        let op = Operation::begin(&ctl, OpKind::BucketMove, "d-x")
            .await
            .unwrap();
        let proof = op.own(&ctl, Vec::new()).await.expect("held");
        proof
            .reprove(&ctl, Vec::new())
            .await
            .expect("held a moment later too");
        // another run took it over (this one stalled, its lease ended, the other took it)
        exec(
            &ctl,
            "update leases set holder = 'run-2', until = cast(strftime('%s','now') as integer) + 900 where name = 'bucket-move:d-x'",
        )
        .await;
        assert!(
            op.still().is_ok(),
            "the flag has not been set by a renewal yet"
        );
        match op.own(&ctl, Vec::new()).await {
            Err(Lost::Taken(name)) => assert_eq!(name, "bucket-move:d-x"),
            other => panic!("the lease is run-2's: {other:?}"),
        }
        op.end().await;
        // a lease that ended, though no other run took it, is not held either
        let late = Operation::begin(&ctl, OpKind::BucketMove, "d-y")
            .await
            .unwrap();
        exec(
            &ctl,
            "update leases set until = cast(strftime('%s','now') as integer) - 1 where name = 'bucket-move:d-y'",
        )
        .await;
        match late.own(&ctl, Vec::new()).await {
            Err(Lost::Taken(_)) => {}
            other => panic!("an ended lease proves nothing: {other:?}"),
        }
        late.end().await;
    });
}

/// The conditions a step names are part of its proof: the row it deletes under, the knob it wrote.
/// One that does not hold is `Changed` with the step's own words; a database that cannot be read
/// is `Unknown`, never "held".
#[test]
fn c1_1_the_proof_includes_the_checks_of_the_step_and_fails_closed_on_a_failed_read() {
    with_db(|ctl| async move {
        exec(
            &ctl,
            "insert into node_config(key, value) values('bucket_move:d-x', '1:100:2')",
        )
        .await;
        let op = Operation::begin(&ctl, OpKind::BucketMove, "d-x")
            .await
            .unwrap();
        let knob = |value: &str| {
            (
                Check::Exists(
                    "select 1 from node_config where key = ? and value = ?".into(),
                    args!["bucket_move:d-x", value],
                ),
                "the move's knob is not the value this run wrote".to_string(),
            )
        };
        op.own(&ctl, vec![knob("1:100:2")])
            .await
            .expect("the knob is the one this run wrote");
        match op.own(&ctl, vec![knob("1:999:2")]).await {
            Err(Lost::Changed(why)) => assert!(why.contains("knob"), "{why}"),
            other => panic!("another value: {other:?}"),
        }
        // the database cannot answer the lease row
        exec(&ctl, "drop table leases").await;
        match op.own(&ctl, Vec::new()).await {
            Err(Lost::Unknown(_)) => {}
            other => panic!("a failed read is no proof: {other:?}"),
        }
        drop(op);
    });
}

/// The command table's `lease` column and the kinds of run name the same leases: a kind of run is
/// a lease some command says it takes, and every lease of the table is a kind of run (every long
/// command moved to [`Operation`], X-AR1-7).
#[test]
fn every_kind_of_run_is_a_lease_of_the_command_table() {
    use crate::ctl::command_spec::COMMANDS;
    let kinds: std::collections::BTreeSet<&str> =
        OpKind::ALL.iter().map(|k| k.lease_name()).collect();
    assert_eq!(kinds.len(), OpKind::ALL.len(), "two kinds, one lease name");
    let named: std::collections::BTreeSet<&str> = COMMANDS.iter().filter_map(|c| c.lease).collect();
    assert_eq!(
        kinds, named,
        "a lease of the table that is no kind, or the other way round"
    );
    // the commands of the runs
    for (command, lease) in [
        ("node provision", "node-provision"),
        ("node move", "node-provision"),
        ("node replace", "node-replace"),
        ("site drain", "site-drain"),
        ("bucket move", "bucket-move"),
        ("secrets rotate", "token-master"),
        ("rollout start", "rollout"),
        ("rollback", "rollout"),
        ("block rekey", "block-rekey"),
        ("backup restore", "restore"),
        ("offsite restore", "restore"),
        ("meta skip", "restore"),
        ("meta retry", "restore"),
    ] {
        let row = COMMANDS
            .iter()
            .find(|c| c.path == command)
            .unwrap_or_else(|| panic!("no row for {command}"));
        assert_eq!(row.lease, Some(lease), "{command}");
    }
}

/// X-DELTA-OPS-CMD-31, X-DELTA-STRUCT-KIT-12: `OpKind::ALL` is the enumeration, whole and in order,
/// and every registry keyed by it (the cut matrices of rf5_gate_tests, the leases of the command
/// table, the begin sites) sees a new kind of run. `ALL` and the enum come out of one list
/// (`op_kinds!`), so they cannot differ; the count here is the compiler's own - `lease_name` is an
/// exhaustive match, one arm per kind, and a kind without an arm does not compile - read from the
/// source, not from `ALL` (the test it replaces compared `ALL` with the places it was listed at
/// itself, so a ninth kind that nobody added to a hand-written `ALL` passed it).
#[test]
fn x_delta_ops_cmd_31_all_lists_every_kind_of_run_in_order() {
    for (i, kind) in OpKind::ALL.iter().enumerate() {
        assert_eq!(
            *kind as usize, i,
            "{kind:?} is not at its place in OpKind::ALL"
        );
    }
    list_matches_the_match(OpKind::ALL.len(), include_str!("operation.rs"))
        .expect("a kind of run is missing from ALL");
}

/// The kinds `lease_name` names, as the exhaustive match of the source says them (`OpKind::X =>`).
fn kinds_of_lease_name(src: &str) -> Vec<String> {
    use azlin_proto::pins::source::{items, without_tests};
    let toks = without_tests(&lex(src));
    let item = items(&toks)
        .into_iter()
        .find(|i| i.name == "lease_name")
        .expect("lease_name");
    let t = &item.toks;
    (0..t.len().saturating_sub(5))
        .filter(|&i| {
            t[i].is_ident("OpKind")
                && t[i + 1].is_punct(':')
                && t[i + 2].is_punct(':')
                && t[i + 4].is_punct('=')
                && t[i + 5].is_punct('>')
        })
        .filter_map(|i| t[i + 3].ident().map(String::from))
        .collect()
}

/// Whether a list of `listed` kinds is as long as the match of `src` has arms.
fn list_matches_the_match(listed: usize, src: &str) -> Result<(), String> {
    let arms = kinds_of_lease_name(src);
    if arms.len() == listed {
        Ok(())
    } else {
        Err(format!(
            "{listed} kinds listed, the arms of lease_name are {arms:?}"
        ))
    }
}

/// The reader finds the arms of a match, and a list that is shorter than the match is seen: a
/// source with three kinds and a list of two is the second list this finding is about.
#[test]
fn x_delta_struct_kit_12_a_list_shorter_than_the_match_is_seen() {
    let planted = "impl OpKind { pub const fn lease_name(self) -> &'static str { match self { OpKind::A => \"a\", OpKind::B => \"b\", OpKind::C => \"c\", } } }";
    assert_eq!(kinds_of_lease_name(planted), ["A", "B", "C"]);
    let said = list_matches_the_match(2, planted).expect_err("a ninth kind nobody listed");
    assert!(said.contains("2 kinds listed"), "{said}");
    list_matches_the_match(3, planted).expect("a list as long as the match");
}

/// A kind with no target (`token-master`, `rollout`) is its bare lease name, the name the command
/// table and the runs before [`Operation`] used; one with a target adds it.
#[test]
fn x_ar1_7_a_kind_without_a_target_is_its_bare_lease_name() {
    assert_eq!(OpKind::TokenMaster.lease_for(""), "token-master");
    assert_eq!(OpKind::Rollout.lease_for(""), "rollout");
    assert_eq!(OpKind::BlockRekey.lease_for("b1"), "block-rekey:b1");
    assert_eq!(OpKind::Restore.lease_for("database"), "restore:database");
    for k in OpKind::ALL {
        assert!(k.ttl().get() > 0, "{k:?}");
    }
}

/// A rollout and a token-master rotation do not run beside each other: the rollout signs every row
/// the nodes trust with the keychain's generation, and a rotation retires one meanwhile (X-AR1-6).
/// Each refuses to start while the other's lease is held, gives its own lease back when it
/// refuses, and starts once the other ended.
#[test]
fn x_ar1_6_a_rollout_and_a_token_master_rotation_exclude_each_other() {
    with_db(|ctl| async move {
        let rotation = Operation::begin(&ctl, OpKind::TokenMaster, "")
            .await
            .expect("a rotation");
        let e = Operation::begin(&ctl, OpKind::Rollout, "")
            .await
            .expect_err("a rollout beside a rotation");
        let said = format!("{e:#}");
        assert!(
            said.contains("token-master") && said.contains("does not run beside"),
            "{said}"
        );
        assert_eq!(crate::ctl::out::kind_of(&e), crate::ctl::out::REFUSED);
        // the refused rollout gave its lease back
        let n: i64 = ctl
            .rows(
                "select count(*) as n from leases where name = 'rollout'",
                vec![],
            )
            .await
            .unwrap()[0]["n"]
            .parse()
            .unwrap();
        assert_eq!(n, 0, "a refused run kept its lease");
        rotation.end().await;
        let rollout = Operation::begin(&ctl, OpKind::Rollout, "")
            .await
            .expect("a rollout once the rotation ended");
        let e = Operation::begin(&ctl, OpKind::TokenMaster, "")
            .await
            .expect_err("a rotation beside a rollout");
        assert!(format!("{e:#}").contains("rollout"), "{e:#}");
        // the other kinds exclude nothing
        let rekey = Operation::begin(&ctl, OpKind::BlockRekey, "b1")
            .await
            .expect("a rekey beside a rollout");
        rekey.end().await;
        rollout.end().await;
    });
}

/// `rollback` is the way out of a rollout that goes wrong and does not wait for it: it takes the
/// lease over, and the rollout it took it from finds the lease gone at its next proof. Only a
/// kind that pre-empts may.
#[test]
fn x_ar1_7_a_rollback_takes_the_rollouts_lease_over_and_the_rollout_stops() {
    with_db(|ctl| async move {
        let rollout = Operation::begin(&ctl, OpKind::Rollout, "")
            .await
            .expect("a rollout");
        rollout.own(&ctl, Vec::new()).await.expect("its lease");
        let e = Operation::begin(&ctl, OpKind::Rollout, "")
            .await
            .expect_err("a second rollout waits for the first");
        assert!(format!("{e:#}").contains("held by another run"), "{e:#}");
        let rollback = Operation::begin_preempting(&ctl, OpKind::Rollout, "")
            .await
            .expect("a rollback takes it over");
        rollback
            .own(&ctl, Vec::new())
            .await
            .expect("the rollback holds it now");
        match rollout.own(&ctl, Vec::new()).await {
            Err(Lost::Taken(name)) => assert_eq!(name, "rollout"),
            other => panic!("the rollout still thinks it holds the lease: {other:?}"),
        }
        // a kind that does not pre-empt cannot take a lease over
        let e = Operation::begin_preempting(&ctl, OpKind::BucketMove, "d-x")
            .await
            .expect_err("a bucket move does not pre-empt");
        assert!(format!("{e:#}").contains("does not pre-empt"), "{e:#}");
        rollback.end().await;
        rollout.end().await;
    });
}

/// How many rows the lease `name` has.
async fn lease_rows(ctl: &Ctl, name: &str) -> usize {
    ctl.client
        .query(
            "select 1 from leases where name = ?",
            azlin_proto::args![name],
        )
        .await
        .unwrap()
        .len()
}

/// OPS-CMD-2 (the cancel driver, through the function every run goes through): a Stop that arrives
/// while a destructive run waits on a provider did not stop the run, it DROPPED it at that await -
/// `Operation::end` never ran, so the lease `node-provision:n7` stayed for its 30 minutes and the
/// same operator's re-run was refused "held by another run", and the `Progress` record the window
/// shows died with the future. A change is never dropped now: the wait ends, the run asks its
/// checkpoint, ends with `Cancelled`, gives its lease back, and its error carries what it did and
/// what finishes it.
#[test]
fn ops_cmd_2_a_stop_while_a_change_waits_gives_its_lease_back_and_keeps_its_record() {
    use crate::ctl::out::{error_body, Progress};
    use crate::ctx::{drive, Effect, Halt};
    with_db(|ctl| async move {
        let io = crate::Io::new(std::io::sink(), std::io::sink());
        let cancel = io.cancel.clone();
        let (_run, entered) = crate::ctx::begin(io);
        // Stop is pressed 150 ms in; the run is parked at the provider's answer until 600 ms
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let answer = drive(Effect::Destructive, async {
            let op = Operation::begin(&ctl, OpKind::NodeProvision, "n7").await?;
            let mut p = Progress::new();
            p.did("registered n7 in slot 3 of b1");
            p.next("azctl node move n7 2345004 --provider dedicated --yes");
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            let stopped = p.check(super::checkpoint(Some(&op)));
            // the cleanup every long command has (the admission's `Admitted::end` in production): the
            // lease goes back whatever happened
            op.end().await;
            stopped.map(|()| 0)
        })
        .await;
        drop(entered);
        let e = match answer {
            Err(Halt::Failed(e)) => e,
            Err(Halt::Cancelled) => panic!("the run was dropped at its await: no cleanup ran"),
            Ok(code) => panic!("the run went past its checkpoint ({code})"),
        };
        assert!(crate::ctx::was_cancelled(&e), "{e:#}");
        let body = error_body(&e).error;
        assert_eq!(body.completed, ["registered n7 in slot 3 of b1"], "{e:#}");
        assert_eq!(
            body.next.as_deref(),
            Some("azctl node move n7 2345004 --provider dedicated --yes")
        );
        assert_eq!(
            lease_rows(&ctl, "node-provision:n7").await,
            0,
            "the stopped run kept its lease"
        );
        // the operator's re-run is not refused
        Operation::begin(&ctl, OpKind::NodeProvision, "n7")
            .await
            .expect("the lease is free again")
            .end()
            .await;
    });
}

/// The same stop for a READ: it holds nothing, so it is still dropped at its await, at once (a
/// `status` that waits a minute for a node is answered in a few seconds).
#[test]
fn ops_cmd_2_a_stop_while_a_read_waits_still_drops_it_at_once() {
    use crate::ctx::{drive, Effect, Halt};
    with_db(|_ctl| async move {
        let io = crate::Io::new(std::io::sink(), std::io::sink());
        let cancel = io.cancel.clone();
        let (_run, entered) = crate::ctx::begin(io);
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let began = std::time::Instant::now();
        let answer = drive(Effect::Read, async {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            Ok(0)
        })
        .await;
        drop(entered);
        assert!(matches!(answer, Err(Halt::Cancelled)));
        assert!(began.elapsed() < std::time::Duration::from_secs(10));
    });
}

// ---- the gates ---------------------------------------------------------------------------------

/// The tokens of the parameter list of `fn <name>` in `code`, none when there is no such function.
fn params_of(code: &str, name: &str) -> Option<Vec<Tok>> {
    let t = lex(code);
    let at = t
        .windows(2)
        .position(|w| w[0].is_ident("fn") && w[1].is_ident(name))?;
    let open = (at..t.len()).find(|&i| t[i].is_punct('('))?;
    let mut depth = 0usize;
    let mut out = Vec::new();
    for tok in &t[open..] {
        match tok {
            Tok::Punct('(') => depth += 1,
            Tok::Punct(')') => {
                depth -= 1;
                if depth == 0 {
                    return Some(out);
                }
            }
            other => out.push(other.clone()),
        }
    }
    None
}

/// Functions that reset, boot, format or delete something and the witness each takes (RF22 gate
/// `ar1_gate_destructive_functions_take_a_proof`): a new caller cannot reach them without having
/// claimed the server or proved the run's lease.
const DESTRUCTIVE: &[(&str, &str, &str)] = &[
    (
        "iso/crates/azctl/src/ctl/fleet.rs",
        "boot_rescue",
        "Claimed",
    ),
    ("iso/crates/azctl/src/ctl/fleet.rs", "flash", "Claimed"),
    // the old copy of a moved bucket, deleted batch by batch under the run's lease, and the Raft
    // purge before it (`finish_purging` proves the lease with `own` before `/admin/purge-moved`)
    // (X-DELTA-OPS-CMD-31)
    ("iso/crates/azctl/src/ctl/fleet.rs", "delete_all", "Owned"),
    // it also takes the servers' word that the bucket is at another place too, so the only copy is
    // never deleted (S0574)
    ("iso/crates/azctl/src/ctl/fleet.rs", "delete_all", "Apart"),
    (
        "iso/crates/azctl/src/ctl/fleet.rs",
        "finish_purging",
        "Operation",
    ),
    // a reset and a rescue boot at a provider: the trait method every adapter implements takes the
    // server the provider itself listed (`check_server` -> `RentedServer`), never an address typed
    (
        "iso/crates/azctl/src/ctl/providers/adapter.rs",
        "reset",
        "RentedServer",
    ),
    (
        "iso/crates/azctl/src/ctl/providers/adapter.rs",
        "rescue",
        "RentedServer",
    ),
];

#[test]
fn ar1_gate_destructive_functions_take_a_proof() {
    // the finder's own cases
    let with = params_of(
        "pub fn flash(server: &Claimed<Server>, x: u8) -> u8 { 0 }",
        "flash",
    );
    assert!(with.is_some_and(|p| p.iter().any(|t| t.is_ident("Claimed"))));
    let without = params_of("pub fn flash(ip: &str) {}", "flash");
    assert!(without.is_some_and(|p| !p.iter().any(|t| t.is_ident("Claimed"))));
    assert!(params_of("pub fn other() {}", "flash").is_none());
    let files = gate::files(&[Root {
        dir: "iso/crates/azctl/src",
        min_files: 100,
    }]);
    for (rel, name, witness) in DESTRUCTIVE {
        let file = files
            .iter()
            .find(|f| f.rel == *rel)
            .unwrap_or_else(|| panic!("{rel} is not read"));
        let params =
            params_of(&file.text, name).unwrap_or_else(|| panic!("{rel} has no function {name}"));
        assert!(
            params.iter().any(|t| t.is_ident(witness)),
            "{rel}: `{name}` destroys something and takes no `{witness}`"
        );
    }
}

/// Destructive functions that take NO proof, listed so that they are seen (X-DELTA-OPS-CMD-31): the
/// registry above can only vouch for a function that takes a witness. A function moves to
/// [`DESTRUCTIVE`] when it does; the list only shrinks.
const WITHOUT_PROOF: &[(&str, &str, &str)] = &[
    (
        "iso/crates/azctl/src/ctl/fleet.rs",
        "remove_under",
        "takes `Option<&Operation>`: `Fence::run` removes a node's rows with no lease (`server add --replacing`, servers.rs)",
    ),
    (
        "iso/crates/azctl/src/ctl/fleet.rs",
        "cancel_server_of",
        "cancels a server at the provider on the operator's `yes`; it takes the node's signed row, and refuses an address one of our nodes stands on",
    ),
];

/// X-DELTA-OPS-CMD-31: the proof registry names what it lists. Every function of [`DESTRUCTIVE`] and
/// of [`WITHOUT_PROOF`] exists in its file (a rename or a deletion fails here, not silently), the
/// two lists share none, and the list without a proof only shrinks. It holds the functions the
/// review found missing: the move's `delete_all` and `finish_purging`, the providers' `reset` and
/// `rescue`, and the two that take no witness.
#[test]
fn x_delta_ops_cmd_31_the_proof_registry_lists_the_destructive_functions_it_found_missing() {
    let files = gate::files(&[Root {
        dir: "iso/crates/azctl/src",
        min_files: 100,
    }]);
    for (rel, name, _) in DESTRUCTIVE.iter().chain(WITHOUT_PROOF) {
        let file = files
            .iter()
            .find(|f| f.rel == *rel)
            .unwrap_or_else(|| panic!("{rel} is not read"));
        assert!(
            params_of(&file.text, name).is_some(),
            "{rel} has no function {name}: a renamed destructive function leaves the registry"
        );
    }
    for (rel, name, why) in WITHOUT_PROOF {
        assert!(
            !DESTRUCTIVE.iter().any(|d| d.0 == *rel && d.1 == *name),
            "{name} is in both lists"
        );
        assert!(why.len() > 30, "{name}: say why it takes no proof");
    }
    for want in [
        "delete_all",
        "finish_purging",
        "reset",
        "rescue",
        "boot_rescue",
        "flash",
    ] {
        assert!(
            DESTRUCTIVE.iter().any(|d| d.1 == want),
            "{want} destroys something and is not in the proof registry"
        );
    }
    assert!(
        WITHOUT_PROOF.len() <= 2,
        "WITHOUT_PROOF only shrinks (2 when it was made, X-DELTA-OPS-CMD-31)"
    );
}

/// A lease is taken through `Operation::begin` and nowhere else: `Ctl::take_lease` (the flag-judged
/// `HeldLease`) is gone, and a call of it would not compile (RF22 gate, X-AR1-7).
#[test]
fn x_ar1_7_no_lease_is_taken_outside_operation() {
    const NEEDLE: &str = ".take_lease(";
    Gate {
        name: "Ctl::take_lease outside operation.rs",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![Needle::text(
            NEEDLE,
            &["    let l = ctl.take_lease(name, ttl).await?;"],
            &["    let op = Operation::begin(ctl, kind, target).await?;"],
        )],
        // every long command moved to Operation::begin (B30-OPS-B moved the token master's rotation
        // last): the count is 0 and `Ctl::take_lease` and `HeldLease` are gone
        allows: &[],
    }
    .run();
}

/// Every kind of run is taken by some command (RF22 gate): a kind nobody takes is a lease the command
/// table names and nothing holds. A command takes its lease by its ADMISSION (`lease_tests::LEASED`:
/// a command line of every row whose admission holds it, in `every_leased_row_is_admitted_with_its_
/// lease`) or, for a rollback, through its row after its confirmation (`lease_tests::TAKEN_OVER`).
/// This asks that each kind of the enumeration is one of those rows' lease: the old form of this
/// test looked for `begin(OpKind::<Kind>` at the arms, which is how a row named a lease for a year
/// that no arm took.
#[test]
fn x_ar1_7_every_kind_of_run_is_begun_by_some_command() {
    use crate::ctl::command_spec::spec_of;
    use crate::ctl::lease_tests::{LEASED, TAKEN_OVER};
    for kind in OpKind::ALL {
        let taken = LEASED
            .iter()
            .map(|l| l.row)
            .chain(TAKEN_OVER.iter().copied())
            .filter(|row| spec_of(row).and_then(|s| s.lease) == Some(kind.lease_name()))
            .count();
        assert!(
            taken > 0,
            "no command takes {kind:?}: its lease is in the table and nothing holds it"
        );
    }
}

/// ARCH29 C5b: a lease is begun in operation.rs (the constructors) and in command_spec.rs (the
/// admission: `admit`, and `admit_inside` for a command another command runs inside itself) and
/// nowhere else. A hand `Operation::begin(` in an arm or a library function is how a row named a
/// lease for a year that its arm did not take (X-DELTA-OPS-CMD-1): the row's lease is taken by its
/// admission, and the arm is handed the run. An exception elsewhere is a comment at the hit with its
/// reason and a register id (`// gate:Operation::begin( allow: <why> [<id>]`), never a count.
#[test]
fn arch29_c5b_no_lease_is_begun_outside_operation_and_the_admission() {
    use azlin_proto::pins::gate::kit::{Debt, Gate as KitGate};
    use azlin_proto::pins::gate::Allow;
    KitGate {
        name: "a lease begun outside operation.rs and command_spec.rs",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![
            Needle::text(
                "Operation::begin(",
                &[
                    "    let op = Operation::begin(ctl, OpKind::BucketMove, bucket).await?;",
                    "    let op = super::operation::Operation::begin(&ops.ctl, kind, target).await?;",
                ],
                &[
                    "    let op = begin(ctl, spec, kind, target).await?;",
                    "    let op = Operation::begin_preempting(ctl, kind, target).await?;",
                    "    let held = admitted.held()?;",
                ],
            ),
            Needle::text(
                "Operation::begin_preempting(",
                &["    let op = Operation::begin_preempting(ctl, OpKind::Rollout, \"\").await?;"],
                &["    let op = Operation::begin(ctl, kind, target).await?;"],
            ),
            Needle::text(
                "Operation::begin_if_set_up(",
                &["    let op = Operation::begin_if_set_up(ctl, OpKind::Restore, \"database\").await?;"],
                &["    let op = Operation::begin(ctl, kind, target).await?;"],
            ),
        ],
        allows: &[
            Allow::file(
                "iso/crates/azctl/src/ctl/operation.rs",
                "the constructors of a lease: `begin_if_set_up` is `begin` in a database that has its table",
            ),
            Allow::file(
                "iso/crates/azctl/src/ctl/command_spec.rs",
                "the admission: the one place a lease is taken, by the row's name and mode",
            ),
        ],
        debt: Debt::None,
    }
    .run();
}
