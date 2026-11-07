//! A long run holds a lease and a destructive step takes the proof of it (ARCH28 RF22, AR1-1;
//! REVIEW28 C1-1, X-AR1-7).

use azlin_proto::args;
use azlin_proto::hrana::Check;
use azlin_proto::pins::gate::{self, Allow, Gate, Needle, Root};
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
        let none = Operation::begin_unless_plan(&ctl, OpKind::NodeReplace, "n1", true)
            .await
            .unwrap();
        assert!(none.is_none());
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
        let e = super::still(Some(&op)).expect_err("the loop's boundary");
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

/// The leases of the command table whose commands have not moved to [`Operation`] yet (their lanes
/// do: the token master's rotation, release rollouts, block rekeys and restores). Only shrinks.
const LEASES_NOT_YET_MOVED: &[&str] = &["block-rekey", "restore", "rollout", "token-master"];

/// The command table's `lease` column and the kinds of run name the same leases: a kind of run is
/// a lease some command says it takes, and the leases of the table that are no kind yet are the
/// listed ones, no others.
#[test]
fn every_kind_of_run_is_a_lease_of_the_command_table() {
    use crate::ctl::command_spec::COMMANDS;
    let kinds: std::collections::BTreeSet<&str> =
        OpKind::ALL.iter().map(|k| k.lease_name()).collect();
    assert_eq!(kinds.len(), OpKind::ALL.len(), "two kinds, one lease name");
    let named: std::collections::BTreeSet<&str> = COMMANDS.iter().filter_map(|c| c.lease).collect();
    assert!(kinds.is_subset(&named), "{kinds:?} against {named:?}");
    let rest: Vec<&str> = named.difference(&kinds).copied().collect();
    assert_eq!(rest, LEASES_NOT_YET_MOVED);
    // the commands of this lane's runs
    for (command, lease) in [
        ("node provision", "node-provision"),
        ("node move", "node-provision"),
        ("node replace", "node-replace"),
        ("site drain", "site-drain"),
        ("bucket move", "bucket-move"),
    ] {
        let row = COMMANDS
            .iter()
            .find(|c| c.path == command)
            .unwrap_or_else(|| panic!("no row for {command}"));
        assert_eq!(row.lease, Some(lease), "{command}");
    }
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

/// A lease is taken through `Operation::begin`; `Ctl::take_lease` (the flag-judged `HeldLease`) is
/// called where the lane that owns the call has not moved it yet, and the count only goes down.
#[test]
fn x_ar1_7_take_lease_is_called_only_where_its_owner_has_not_moved_to_operation() {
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
        allows: &[Allow::exactly(
            "iso/crates/azctl/src/ctl/secrets.rs",
            NEEDLE,
            1,
            "B30-OPS-B: the token master's rotation moves to Operation::begin(OpKind::TokenMaster)",
        )],
    }
    .run();
}
