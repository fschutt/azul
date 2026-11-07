//! The typed calls as a program that links azctl uses them: what they answer, and what they
//! never write to the run's output.

use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use super::*;

/// A writer the test reads back.
#[derive(Clone, Default)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Sink {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// A run whose configuration, keychain and secrets repo live in `dir`: the encrypted file
/// keychain stands in for the OS one, so the test never touches the machine's keychain.
fn io_in(dir: &Path) -> (Io, Sink, Sink) {
    let (out, err) = (Sink::default(), Sink::default());
    let io = Io::new(out.clone(), err.clone())
        .with_var("AZLIN_CONFIG_DIR", dir.join("config"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
        .with_var("AZLIN_DEV_STATE", dir.join("dev"));
    (io, out, err)
}

#[test]
fn secrets_init_hands_a_new_recovery_key_back_as_data_and_never_writes_it_out() {
    let dir = tempfile::tempdir().unwrap();
    let (io, out, err) = io_in(dir.path());
    let done = secrets_init(io, Some("trial"), true).expect("secrets init");
    let key = done
        .recovery
        .as_ref()
        .expect("a new identity comes with its recovery key");
    assert!(
        key.expose().starts_with("AGE-SECRET-KEY-"),
        "not an age identity"
    );
    let said = format!("{}{}", out.text(), err.text());
    assert!(
        !said.contains("AGE-SECRET-KEY"),
        "the private key went to the run's output: {said}"
    );
    assert!(
        !format!("{done:?}").contains("AGE-SECRET-KEY"),
        "Debug shows the private key"
    );
    assert!(done.public_key.starts_with("age1"), "{}", done.public_key);
    assert!(Path::new(&done.repo).join(".age-recipients").exists());
}

#[test]
fn a_second_secrets_init_finds_the_identity_and_has_no_new_key_to_keep() {
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let first = secrets_init(io, Some("trial"), true).expect("secrets init");
    let (io, out, err) = io_in(dir.path());
    let again = secrets_init(io, Some("trial"), true).expect("secrets init again");
    assert!(again.recovery.is_none(), "the identity was there already");
    assert_eq!(again.public_key, first.public_key);
    assert!(!format!("{}{}", out.text(), err.text()).contains("AGE-SECRET-KEY"));
}

/// ARCH28 AR3-2 N-1, through the call the GUI's go-live window makes: a keychain that cannot say
/// whether the age identity is there stops `secrets_init`, and the window gets `failed` with the
/// keychain's reason; no new identity is stored over the one there.
#[test]
fn x_ar3_n1_the_window_gets_failed_with_the_keychains_reason_and_no_new_identity() {
    use super::super::keychain::tests::{run_with, Counting, LOCKED};
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(Counting::default());
    let first = secrets_init(run_with(&store, dir.path()), Some("trial"), true)
        .expect("the first init makes the identity");
    let held = store.held(super::super::secrets::IDENTITY_SECRET);
    assert!(held.is_some());
    let writes = store.writes();

    store.lock_up(true);
    let f = secrets_init(run_with(&store, dir.path()), Some("trial"), true)
        .expect_err("N-1: a keychain that could not be read was taken for one without an identity");
    assert_eq!(f.kind, kinds::FAILED, "{f:?}");
    assert!(
        f.message.contains(LOCKED),
        "the reason reaches the window: {f:?}"
    );
    assert_eq!(store.held(super::super::secrets::IDENTITY_SECRET), held);
    assert_eq!(store.writes(), writes);
    // the plan the window shows first says the same, instead of promising a new identity
    let f = secrets_init_plan(run_with(&store, dir.path()), Some("trial"), true)
        .expect_err("the plan on a keychain that cannot say");
    assert_eq!(f.kind, kinds::FAILED, "{f:?}");

    store.lock_up(false);
    let again = secrets_init(run_with(&store, dir.path()), Some("trial"), true).expect("again");
    assert_eq!(again.public_key, first.public_key);
    assert!(again.recovery.is_none());
}

#[test]
fn secrets_init_has_a_plan_that_creates_nothing() {
    use clap::Parser;
    let cli = crate::ctl::Cli::try_parse_from(["azctl", "secrets", "init", "--local", "--dry-run"]);
    assert!(
        cli.is_ok(),
        "AzCtl plans `secrets init --local --dry-run`: {:?}",
        cli.err()
    );
    let dir = tempfile::tempdir().unwrap();
    let (io, out, err) = io_in(dir.path());
    let plan = secrets_init_plan(io, Some("trial"), true).expect("the plan");
    assert!(plan.dry_run);
    assert!(!plan.steps.is_empty());
    assert!(
        !dir.path().join("config").join("secrets").exists(),
        "the plan made the repo"
    );
    assert!(!format!("{}{}", out.text(), err.text()).contains("AGE-SECRET-KEY"));
}

// ---- the local stack ------------------------------------------------------------------------------

/// The plan of a start under the run's settings: what would start, and nothing starts.
#[test]
fn the_stack_plan_says_what_would_start_and_starts_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let s = stack_plan(io, &StackRequest::default()).expect("a plan");
    assert!(s.on(Component::ControlDb) && s.on(Component::Storage));
    assert!(
        !dir.path().join("dev").join("dev.json").exists(),
        "nothing started"
    );
}

#[test]
fn a_stack_that_does_not_run_is_stopped_and_has_nothing_to_check_or_open() {
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let st = stack_status(io, false).expect("a status");
    assert_eq!(st.state, StackState::Stopped);
    assert!(
        st.parts.iter().all(|p| p.state == PartState::Off),
        "{:?}",
        st.parts
    );
    assert_eq!(st.parts.len(), Component::ALL.len());
    let (io, _, _) = io_in(dir.path());
    assert_eq!(stack_check(io).unwrap_err().kind, "no_environment");
    let (io, _, _) = io_in(dir.path());
    assert_eq!(
        open_azdrive(io, TestProfile::A).unwrap_err().kind,
        "no_environment"
    );
}

/// Without QEMU the servers cannot run as VMs: the GUI greys VM mode out with a plain reason and
/// one line on how to get it; process mode still works.
#[test]
fn without_qemu_vm_mode_says_why_in_plain_words() {
    let mut cfg = crate::localcfg::LocalConfig::default();
    cfg.paths.qemu_arm = Some(std::path::PathBuf::from("/nonexistent/qemu-system-aarch64"));
    cfg.paths.qemu_x86 = Some(std::path::PathBuf::from("/nonexistent/qemu-system-x86_64"));
    let why = vms_unavailable(&cfg).expect("no QEMU");
    assert!(why.contains("QEMU is not installed"), "{why}");
    assert!(why.contains("brew install qemu"), "{why}");
    assert!(why.contains("processes"), "process mode still works: {why}");
}

// ---- REVIEW28 C2-1: a typed change in live is gated as the command line's is ----------------------

/// The window's Deploy, map Apply and Restore ran a typed call that wrote no audit row in live,
/// where `azctl map apply --yes` writes one first and stops when the trail refuses it (M13). A
/// `call_mut` in live gets the row before its closure runs: no control database is configured for
/// live in this run, so the row cannot be written, and the closure never runs.
#[test]
fn c2_1_a_typed_change_in_live_stops_when_the_audit_trail_cannot_be_reached_and_never_runs() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let ran = Arc::new(AtomicBool::new(false));
    let seen = ran.clone();
    let answer: Result<(), Failure> = call_mut(
        io,
        Some("live"),
        "golive worker deploy",
        false,
        move |_, _, _| async move {
            seen.store(true, Ordering::SeqCst);
            Ok(())
        },
    );
    let e = answer.expect_err("the audit row cannot be written");
    assert!(
        matches!(e.kind.as_str(), kinds::NOT_CONFIGURED | kinds::REFUSED),
        "{e:?}"
    );
    assert!(
        !ran.load(Ordering::SeqCst),
        "the change ran without its audit row"
    );
}

/// A plan writes no row, and a change in trial needs none: both run the closure and need no
/// database.
#[test]
fn c2_1_a_typed_plan_in_live_and_a_typed_change_in_trial_run_without_an_audit_row() {
    let dir = tempfile::tempdir().unwrap();
    for (env, dry_run) in [("live", true), ("trial", false)] {
        let (io, _, _) = io_in(dir.path());
        let answer: Result<&str, Failure> = call_mut(
            io,
            Some(env),
            "golive worker deploy",
            dry_run,
            |_, _, _| async move { Ok("ran") },
        );
        assert_eq!(answer.expect("runs"), "ran", "{env} dry_run {dry_run}");
    }
}

/// An action the table does not know does not run, in any environment: a new typed change cannot
/// skip the question by not being listed.
#[test]
fn c2_1_a_typed_change_the_table_does_not_know_does_not_run() {
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let answer: Result<(), Failure> = call_mut(
        io,
        Some("trial"),
        "golive launch-everything",
        false,
        |_, _, _| async move { Ok(()) },
    );
    let e = answer.expect_err("no row");
    assert_eq!(e.kind, kinds::REFUSED, "{e:?}");
}

// ---- X-DELTA-OPS-CMD-7: AzCtl's restore into a new database ---------------------------------------

/// The window's disaster restore (`golive_backup_restore`) into a new, empty database: the old
/// code opened the control database through the plain schema gate, which refuses a database
/// without tables ("not set up yet"), and, after a `schema apply`, counted `schema_meta` and the
/// audit row as rows and refused for good. It plans and restores now, and refuses a database in use.
#[test]
fn x_delta_ops_cmd_7_the_typed_restore_goes_into_a_new_database_and_refuses_one_in_use() {
    use azlin_proto::backup::{Export, SchemaRow, TableDump, FORMAT};
    use azlin_proto::hrana::Value;
    let dir = tempfile::tempdir().unwrap();
    // the new database: a stand-in served by a runtime of its own
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let url = rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Arc::new(crate::localdb::Standin::open(None, None).unwrap());
        tokio::spawn(crate::localdb::serve(listener, db));
        format!("libsql://{addr}?tls=0")
    });
    let io_here = || {
        let (io, _, _) = io_in(dir.path());
        io.with_var("AZLIN_TURSO_URL", url.clone())
    };
    // the operator's secrets store (its identity opens the export)
    secrets_init(io_here(), Some("trial"), true).expect("secrets init");
    // an export of a used database, encrypted to the store's recipients
    let rows = vec![
        vec![Value::Integer(1), Value::Text("d_alpha".into())],
        vec![Value::Integer(2), Value::Text("d_beta".into())],
    ];
    let export = Export {
        format: FORMAT.into(),
        env: "trial".into(),
        made_at: 1_760_000_000,
        schema: vec![SchemaRow {
            kind: "table".into(),
            name: "drives".into(),
            sql: "create table drives(id integer primary key, name text)".into(),
        }],
        tables: vec![TableDump::new(
            "drives",
            vec!["id".to_string(), "name".to_string()],
            &rows,
        )],
    };
    let repo = dir.path().join("config").join("secrets");
    let sealed =
        super::super::secrets::encrypt(&repo, &super::super::backup::encode(&export).unwrap())
            .expect("encrypted to the store");
    let file = dir.path().join("turso-trial-2026-11-06.azlb");
    std::fs::write(&file, sealed).unwrap();

    // the plan opens the export and names the new database as empty enough
    let plan = golive_backup_restore(io_here(), Some("trial"), Some(&file), None, true)
        .expect("X-DELTA-OPS-CMD-7: the plan of a restore into a database without tables");
    assert!(plan.dry_run && !plan.done);
    let sha = plan.details["sha256"]
        .as_str()
        .expect("the digest")
        .to_string();
    // the confirmed run restores the file the plan named
    let done = golive_backup_restore(io_here(), Some("trial"), Some(&file), Some(&sha), false)
        .expect("the restore");
    assert!(done.done, "{done:?}");
    assert_eq!(done.result["tables"], 1);
    assert_eq!(done.result["rows"], 2);
    // the database holds the rows now, and a second restore is refused: it is in use
    let n = rt.block_on(async {
        let ctl = super::super::control::Ctl::with_token(&url, None, "trial");
        ctl.client
            .query("select count(*) as n from drives", vec![])
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("n"))
            .unwrap()
    });
    assert_eq!(n, 2);
    let f = golive_backup_restore(io_here(), Some("trial"), Some(&file), Some(&sha), true)
        .expect_err("a database in use");
    assert_eq!(f.kind, kinds::REFUSED, "{f:?}");
    assert!(f.message.contains("holds 2 rows"), "{f:?}");
}
