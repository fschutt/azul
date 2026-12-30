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
    assert!(key.expose().starts_with("s3:"), "not a strong identity");
    let said = format!("{}{}", out.text(), err.text());
    assert!(
        !said.contains(key.expose()),
        "the private key went to the run's output: {said}"
    );
    assert!(
        !format!("{done:?}").contains(key.expose()),
        "Debug shows the private key"
    );
    assert!(
        azlin_proto::keys::check_strong(&done.public_key).is_ok(),
        "{}",
        done.public_key
    );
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
    let key = first.recovery.as_ref().unwrap().expose();
    assert!(!format!("{}{}", out.text(), err.text()).contains(key));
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
    if !cfg!(feature = "dev") {
        // what ships runs no VMs, with QEMU or without: it does not send anybody to install it
        assert_eq!(why, crate::ctl::devsim::VMS_NEED_DEV);
        return;
    }
    assert!(why.contains("QEMU is not installed"), "{why}");
    assert!(why.contains("brew install qemu"), "{why}");
    assert!(why.contains("processes"), "process mode still works: {why}");
}

// ---- REVIEW28 C2-1: a typed change in live is gated as the command line's is ----------------------

/// The window's Deploy, map Apply and Restore ran a typed call that wrote no audit row in live,
/// where `azctl map apply --yes` writes one first and stops when the trail refuses it (M13). A
/// `call` of a change in live gets the row before its closure runs: no control database is configured for
/// live in this run, so the row cannot be written, and the closure never runs.
#[test]
fn c2_1_a_typed_change_in_live_stops_when_the_audit_trail_cannot_be_reached_and_never_runs() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let ran = Arc::new(AtomicBool::new(false));
    let seen = ran.clone();
    let answer: Result<(), Failure> = call(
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
        let answer: Result<&str, Failure> = call(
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
    let answer: Result<(), Failure> = call(
        io,
        Some("trial"),
        "golive launch-everything",
        false,
        |_, _, _| async move { Ok(()) },
    );
    let e = answer.expect_err("no row");
    assert_eq!(e.kind, kinds::REFUSED, "{e:?}");
}

// ---- X-DELTA-OPS-CMD-21: every typed call names a row ------------------------------------------------

/// OPS-CMD-21: `golive_cash_key` called itself local and passed nothing, so a click in LIVE made a
/// key in the shared secrets store with no question and no audit row. It names its row (a change)
/// now, and live's gate runs before its body: no control database is configured for live in this
/// run, so the audit row cannot be written (the trail's own words, "no Turso URL for env live")
/// and no key is made. The old call answered with the secrets store's error, never the trail's.
#[test]
fn ops_cmd_21_a_typed_call_that_called_itself_local_is_gated_in_live_by_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let f = golive_cash_key(io, Some("live")).expect_err("the audit trail cannot be reached");
    assert!(
        matches!(f.kind.as_str(), kinds::NOT_CONFIGURED | kinds::REFUSED),
        "{f:?}"
    );
    assert!(
        f.message.contains("no Turso URL for env live"),
        "the gate must run before the body: {f:?}"
    );
}

/// A typed call of a row that does not exist does not run, whatever it would have declared for
/// itself: a read and a local change need a row now too.
#[test]
fn ops_cmd_21_a_typed_read_or_local_change_the_table_does_not_know_does_not_run() {
    let dir = tempfile::tempdir().unwrap();
    for dry_run in [false, true] {
        let (io, _, _) = io_in(dir.path());
        let answer: Result<(), Failure> = call(
            io,
            Some("trial"),
            "golive show-everything",
            dry_run,
            |_, _, _| async move { Ok(()) },
        );
        assert_eq!(
            answer.expect_err("no row").kind,
            kinds::REFUSED,
            "dry_run {dry_run}"
        );
    }
}

// ---- OPS-CMD-2: Stop, through the typed call the GUI makes ---------------------------------------------

/// A thread that sets the run's cancel flag after `after`, as the GUI's Stop does.
fn stop_after(
    cancel: Arc<std::sync::atomic::AtomicBool>,
    after: std::time::Duration,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        std::thread::sleep(after);
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    })
}

/// OPS-CMD-2 (the library half of A1-2): a Stop while a typed change waits at an await did not
/// stop it, it dropped it - the cleanup arm that gives the lease back never ran and the record of
/// what had been done was never written, so the window said "cancelled" and knew nothing. The
/// change is not dropped now: it finishes its step, ends itself at its next checkpoint, and the
/// answer is a stop (kind `cancelled`) that carries what it did (`completed`) and what finishes it
/// (`next`).
#[test]
fn ops_cmd_2_a_stopped_typed_change_ends_itself_at_its_checkpoint_and_reports_what_it_did() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let setter = stop_after(io.cancel.clone(), std::time::Duration::from_millis(150));
    let cleaned = Arc::new(AtomicBool::new(false));
    let seen = cleaned.clone();
    let answer: Result<(), Failure> = call(
        io,
        Some("trial"),
        "profile register",
        false,
        move |_, _, _| async move {
            let mut p = crate::ctl::out::Progress::new();
            p.did("the first hardware type is registered");
            p.next("azctl profile register kvm-x86-v3-virtio");
            // parked at the await a provider call or a database write is when Stop is pressed
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            let stopped = p.check(crate::ctx::checkpoint());
            // the cleanup arm: Operation::end
            seen.store(true, Ordering::SeqCst);
            stopped
        },
    );
    setter.join().unwrap();
    assert!(
        cleaned.load(Ordering::SeqCst),
        "the change was dropped at its await: its cleanup never ran"
    );
    let f = answer.expect_err("a stopped change");
    assert_eq!(f.kind, CANCELLED_KIND, "{f:?}");
    assert_eq!(
        f.completed,
        ["the first hardware type is registered"],
        "the record of what was done: {f:?}"
    );
    assert_eq!(
        f.next.as_deref(),
        Some("azctl profile register kvm-x86-v3-virtio")
    );
}

/// The same for a change of this computer (a `config set` row), which the old driver dropped too.
#[test]
fn ops_cmd_2_a_stopped_local_change_is_not_dropped_either() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let setter = stop_after(io.cancel.clone(), std::time::Duration::from_millis(150));
    let cleaned = Arc::new(AtomicBool::new(false));
    let seen = cleaned.clone();
    let answer: Result<(), Failure> = call(
        io,
        Some("trial"),
        "config set",
        false,
        move |_, _, _| async move {
            tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            let stopped = crate::ctx::checkpoint();
            seen.store(true, Ordering::SeqCst);
            stopped
        },
    );
    setter.join().unwrap();
    assert!(cleaned.load(Ordering::SeqCst), "dropped at its await");
    assert_eq!(answer.expect_err("stopped").kind, CANCELLED_KIND);
}

/// A read is still dropped at its next await: it holds nothing, and a Stop on a poll that waits a
/// minute is answered at once.
#[test]
fn ops_cmd_2_a_stopped_typed_read_is_still_dropped_at_its_next_await() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let setter = stop_after(io.cancel.clone(), std::time::Duration::from_millis(150));
    let went_on = Arc::new(AtomicBool::new(false));
    let seen = went_on.clone();
    let started = std::time::Instant::now();
    let answer: Result<(), Failure> = call(
        io,
        Some("trial"),
        "status",
        false,
        move |_, _, _| async move {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            seen.store(true, Ordering::SeqCst);
            Ok(())
        },
    );
    setter.join().unwrap();
    let f = answer.expect_err("dropped");
    assert_eq!(f.kind, CANCELLED_KIND, "{f:?}");
    assert!(f.completed.is_empty(), "a read did nothing: {f:?}");
    assert!(!went_on.load(Ordering::SeqCst));
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

/// A plan of a change reads: it is dropped like a read, so a Stop on the window's plan does not
/// wait for the plan's last request (the row says the call changes, the plan changes nothing).
#[test]
fn ops_cmd_2_the_plan_of_a_typed_change_is_dropped_like_a_read() {
    let dir = tempfile::tempdir().unwrap();
    let (io, _, _) = io_in(dir.path());
    let setter = stop_after(io.cancel.clone(), std::time::Duration::from_millis(150));
    let started = std::time::Instant::now();
    let answer: Result<(), Failure> = call(
        io,
        Some("trial"),
        "profile register",
        true,
        |_, _, _| async move {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            Ok(())
        },
    );
    setter.join().unwrap();
    assert_eq!(answer.expect_err("dropped").kind, CANCELLED_KIND);
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

// ---- X-DELTA-OPS-CMD-7: AzCtl's restore into a new database ---------------------------------------

/// `export` as the file that the computer of the run `io` makes for its secrets store `repo`.
fn sealed_here(
    io: Io,
    repo: &std::path::Path,
    export: &azlin_proto::backup::Export,
) -> anyhow::Result<Vec<u8>> {
    let (_run, _entered) = crate::ctx::begin(io);
    let packed = super::super::backup::encode(export).unwrap();
    let signed = super::super::backup::signed("trial", &packed).expect("signed by this computer");
    super::super::secrets::encrypt(repo, &signed)
}

/// The table `drives` with two rows.
fn two_drives() -> azlin_proto::backup::TableDump {
    use azlin_proto::hrana::Value;
    let row = |id: &str| {
        vec![
            Value::Text(format!("d_{id}")),
            Value::Text(format!("d-{id}")),
            Value::Integer(1),
            Value::Text("100GB".into()),
            Value::Integer(1),
            Value::Integer(1),
        ]
    };
    let cols = [
        "id",
        "bucket",
        "block_id",
        "tier",
        "quota_bytes",
        "created_at",
    ]
    .map(String::from)
    .to_vec();
    azlin_proto::backup::TableDump::new("drives", cols, &[row("alpha"), row("beta")])
}

/// An export's `schema_meta` table: the export was made with the schema of this build.
fn this_schema() -> azlin_proto::backup::TableDump {
    use super::super::schema::{EPOCH, VERSION};
    use azlin_proto::hrana::Value;
    let cols = ["id", "epoch", "version", "applied_at"]
        .map(String::from)
        .to_vec();
    let row = [1, EPOCH, VERSION, 1_760_000_000]
        .map(Value::Integer)
        .to_vec();
    azlin_proto::backup::TableDump::new("schema_meta", cols, &[row])
}

/// The window's disaster restore (`golive_backup_restore`) into a new, empty database: the old
/// code opened the control database through the plain schema gate, which refuses a database
/// without tables ("not set up yet"), and, after a `schema apply`, counted `schema_meta` and the
/// audit row as rows and refused for good. It plans and restores now, and refuses a database in use.
#[test]
fn x_delta_ops_cmd_7_the_typed_restore_goes_into_a_new_database_and_refuses_one_in_use() {
    use azlin_proto::backup::{Export, FORMAT};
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
    let export = Export {
        format: FORMAT.into(),
        env: "trial".into(),
        made_at: 1_760_000_000,
        tables: vec![two_drives(), this_schema()],
    };
    let repo = dir.path().join("config").join("secrets");
    let sealed = sealed_here(io_here(), &repo, &export).expect("encrypted to the store");
    let file = dir.path().join("turso-trial-2026-11-06.azlb");
    std::fs::write(&file, sealed).unwrap();

    // the plan opens the export and names the new database as empty enough
    let plan = golive_backup_restore(
        io_here(),
        Some("trial"),
        Some(&file),
        None,
        None,
        OldMaster::Needed,
        true,
    )
    .expect("X-DELTA-OPS-CMD-7: the plan of a restore into a database without tables");
    assert!(plan.dry_run && !plan.done);
    let sha = plan.details["sha256"]
        .as_str()
        .expect("the digest")
        .to_string();
    // the confirmed run restores the file the plan named
    let done = golive_backup_restore(
        io_here(),
        Some("trial"),
        Some(&file),
        Some(&sha),
        None,
        OldMaster::Needed,
        false,
    )
    .expect("the restore");
    assert!(done.done, "{done:?}");
    assert_eq!(done.result["tables"], 2);
    assert_eq!(done.result["rows"], 3);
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
    let f = golive_backup_restore(
        io_here(),
        Some("trial"),
        Some(&file),
        Some(&sha),
        None,
        OldMaster::Needed,
        true,
    )
    .expect_err("a database in use");
    assert_eq!(f.kind, kinds::REFUSED, "{f:?}");
    assert!(f.message.contains("holds 2 rows"), "{f:?}");
}

/// A stand-in control database served by `rt`; its url.
fn standin_in(rt: &tokio::runtime::Runtime) -> String {
    rt.block_on(async {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Arc::new(crate::localdb::Standin::open(None, None).unwrap());
        tokio::spawn(crate::localdb::serve(listener, db));
        format!("libsql://{addr}?tls=0")
    })
}

/// The documented disaster restore (OFFSITE.md, "Restore (a lost or damaged Turso database)") run end
/// to end through the typed call the window makes, against stand-in control databases: the last
/// export of a used database (the real schema, rows of the control plane, an audit trail), a NEW
/// database that only `schema apply` set up, the plan, the confirm with the plan's digest, every
/// table read back as the export had it, and a second restore refused. The pieces were tested
/// apart (a new database without tables in the test above; a set-up one under a lease in
/// lease_tests); nothing ran the sequence whole, with the real schema, through the typed call.
#[test]
fn x_delta_ops_cmd_7_the_documented_sequence_runs_end_to_end_through_the_typed_call() {
    use super::super::control::Ctl;
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (lost, fresh) = (standin_in(&rt), standin_in(&rt));
    let io_at = |url: &str| {
        let (io, _, _) = io_in(dir.path());
        io.with_var("AZLIN_TURSO_URL", url.to_string())
    };
    secrets_init(io_at(&fresh), Some("trial"), true).expect("secrets init");
    // the lost database as the export of the day before saw it: the schema, data, an audit trail
    let at = 1_760_000_000;
    let export = rt.block_on(async {
        use super::super::audit::{append_stmts, entry_hash, AuditKey};
        let old = Ctl::with_token(&lost, None, "trial");
        old.apply_schema().await.expect("the old schema");
        old.client
            .execute(
                "insert into service_status(service, reported_at, token_until) values('token-server', 1, 2)",
                vec![],
            )
            .await
            .unwrap();
        let key = AuditKey::of(azlin_proto::keys::Seed([7; 32]));
        let first = append_stmts(&key, "felix", "", 100, "ctl:felix", "node-add", None);
        let h1 = entry_hash("", 100, "ctl:felix", "node-add", None, &key.id);
        let second = append_stmts(&key, "felix", &h1, 101, "ctl:felix", "bucket-set", None);
        old.client.execute_many(&first).await.unwrap();
        old.client.execute_many(&second).await.unwrap();
        azlin_proto::backup::read_export(&old.client, "trial", at)
            .await
            .expect("the export")
    });
    assert!(
        export
            .tables
            .iter()
            .any(|t| t.name == "rollout_log" && t.rows.len() == 2),
        "setup: the export carries the audit trail"
    );
    let repo = dir.path().join("config").join("secrets");
    let sealed = sealed_here(io_at(&fresh), &repo, &export).expect("encrypted to the store");
    let file = dir.path().join("turso-trial-2026-11-06.azlb");
    std::fs::write(&file, sealed).unwrap();
    // the new database, under the name the old one had: `schema apply` made it, nothing else
    let fresh_ctl = Ctl::with_token(&fresh, None, "trial");
    rt.block_on(async {
        fresh_ctl.apply_schema().await.expect("the new schema");
        let n = fresh_ctl
            .client
            .query("select count(*) as n from schema_meta", vec![])
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("n"))
            .unwrap();
        assert_eq!(n, 1, "setup: schema apply wrote its version row");
    });
    // the plan names the file and its digest, and changes nothing
    let plan = golive_backup_restore(
        io_at(&fresh),
        Some("trial"),
        Some(&file),
        None,
        None,
        OldMaster::Needed,
        true,
    )
    .expect("the plan of the restore into a database `schema apply` made");
    assert!(plan.dry_run && !plan.done, "{plan:?}");
    let sha = plan.details["sha256"]
        .as_str()
        .expect("the digest")
        .to_string();
    let none = rt.block_on(async {
        fresh_ctl
            .client
            .query("select count(*) as n from service_status", vec![])
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("n"))
            .unwrap()
    });
    assert_eq!(none, 0, "the plan wrote nothing");
    // the confirm restores the file the plan named, without --force
    let done = golive_backup_restore(
        io_at(&fresh),
        Some("trial"),
        Some(&file),
        Some(&sha),
        None,
        OldMaster::Needed,
        false,
    )
    .expect("the restore");
    assert!(done.done, "{done:?}");
    // every table reads back as the export had it (the doc: "reads back identical, table by table")
    let back = rt.block_on(async {
        azlin_proto::backup::read_export(&fresh_ctl.client, "trial", at)
            .await
            .expect("the restored database's export")
    });
    for t in &export.tables {
        let b = back
            .tables
            .iter()
            .find(|b| b.name == t.name)
            .unwrap_or_else(|| panic!("{}: the table is not back", t.name));
        assert_eq!(
            b.blake3, t.blake3,
            "{}: reads back as the export had it",
            t.name
        );
    }
    // a second restore is refused: the database is in use now
    let again = golive_backup_restore(
        io_at(&fresh),
        Some("trial"),
        Some(&file),
        Some(&sha),
        None,
        OldMaster::Needed,
        true,
    )
    .expect_err("a database in use");
    assert_eq!(again.kind, kinds::REFUSED, "{again:?}");
    assert!(again.message.contains("holds"), "{again:?}");
}

/// The newest export in the off-site copy is one that a server made. The window's plan says so and
/// names the key; the confirmed run takes that key's export, and refuses it when the key is not
/// named or is another one.
#[test]
fn a_backup_that_a_server_made_is_restored_when_its_maker_is_named() {
    use azlin_proto::backup::{Export, FORMAT};
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let url = standin_in(&rt);
    let io_here = || {
        let (io, _, _) = io_in(dir.path());
        io.with_var("AZLIN_TURSO_URL", url.clone())
    };
    secrets_init(io_here(), Some("trial"), true).expect("secrets init");
    let export = Export {
        format: FORMAT.into(),
        env: "trial".into(),
        made_at: 1_760_000_000,
        tables: vec![two_drives(), this_schema()],
    };
    let sealed = {
        let (_run, _entered) = crate::ctx::begin(io_here());
        let packed = super::super::backup::encode(&export).unwrap();
        let server = ed25519_dalek::SigningKey::from_bytes(&[21; 32]);
        let signed = azlin_proto::backup::sign(&packed, &server);
        super::super::secrets::encrypt(&dir.path().join("config").join("secrets"), &signed)
            .expect("encrypted to the store")
    };
    let file = dir.path().join("turso-trial-2026-11-06.azlb");
    std::fs::write(&file, sealed).unwrap();

    let plan = golive_backup_restore(
        io_here(),
        Some("trial"),
        Some(&file),
        None,
        None,
        OldMaster::Needed,
        true,
    )
    .expect("the plan asks who made it, it does not refuse");
    let detail = |name: &str| plan.details[name].as_str().expect(name).to_string();
    let (sha, maker) = (detail("sha256"), detail("maker"));
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.contains("did not make the backup") && w.contains(&maker)),
        "{plan:?}"
    );
    let run = |maker: Option<&str>| {
        golive_backup_restore(
            io_here(),
            Some("trial"),
            Some(&file),
            Some(&sha),
            maker,
            OldMaster::Needed,
            false,
        )
    };
    for named in [None, Some("another key")] {
        let f = run(named).expect_err("nobody took this maker");
        assert_eq!(f.kind, kinds::REFUSED, "{f:?}");
        assert!(f.message.contains(&maker), "{f:?}");
    }
    let tables = rt.block_on(async {
        super::super::control::Ctl::with_token(&url, None, "trial")
            .client
            .query(
                "select count(*) as n from sqlite_master where type = 'table'",
                vec![],
            )
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("n"))
    });
    assert_eq!(tables, Some(0), "a refused run made a table");
    let done = run(Some(&maker)).expect("the restore");
    assert!(done.done, "{done:?}");
    assert_eq!(done.result["rows"], 3);
}

/// The cluster b1 and its server n1, with no signature that this computer knows.
fn a_strange_cluster() -> [azlin_proto::backup::TableDump; 2] {
    use azlin_proto::backup::TableDump;
    use azlin_proto::hrana::Value;
    let table = |name: &str, fields: &[(&str, Value)]| {
        let cols = fields.iter().map(|(col, _)| (*col).to_string()).collect();
        let row = fields.iter().map(|(_, v)| v.clone()).collect::<Vec<_>>();
        TableDump::new(name, cols, &[row])
    };
    let text = |s: &str| Value::Text(s.to_string());
    [
        table(
            "blocks",
            &[
                ("id", Value::Integer(1)),
                ("name", text("b1")),
                ("endpoint", text("http://b1.test")),
                ("box_pubkey", text("box")),
                ("k", Value::Integer(2)),
                ("m", Value::Integer(1)),
                ("backend", text("local")),
                ("created_at", Value::Integer(1)),
            ],
        ),
        table(
            "nodes",
            &[
                ("id", Value::Integer(1)),
                ("block_id", Value::Integer(1)),
                ("slot", Value::Integer(1)),
                ("name", text("n1")),
                ("sign_pubkey", text("sign1")),
                ("box_pubkey", text("box1")),
                ("cluster_addr", text("10.0.0.1:7000")),
                ("public_url", text("https://n1.test")),
                ("created_at", Value::Integer(1)),
            ],
        ),
    ]
}

/// The only computer with the right token master is lost. The window's plan says that the one here
/// signed none of the servers, and what follows. The run writes the backup only when the person
/// confirmed that.
#[test]
fn a_backup_of_a_lost_token_master_is_restored_after_a_yes_to_what_follows() {
    use azlin_proto::backup::{Export, FORMAT};
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let url = standin_in(&rt);
    let new_master = azlin_proto::master::MasterKey::new(0, [9; 32]).entry();
    let io_here = || {
        let (io, _, _) = io_in(dir.path());
        io.with_var("AZLIN_TURSO_URL", url.clone())
            .with_var("AZLIN_SECRET_TRIAL_TOKEN_MASTER", new_master.clone())
    };
    secrets_init(io_here(), Some("trial"), true).expect("secrets init");
    let [blocks, nodes] = a_strange_cluster();
    let export = Export {
        format: FORMAT.into(),
        env: "trial".into(),
        made_at: 1_760_000_000,
        tables: vec![blocks, nodes, two_drives(), this_schema()],
    };
    let repo = dir.path().join("config").join("secrets");
    let sealed = sealed_here(io_here(), &repo, &export).expect("encrypted to the store");
    let file = dir.path().join("turso-trial-2026-11-06.azlb");
    std::fs::write(&file, sealed).unwrap();

    let restore = |sha: Option<&str>, old_master: OldMaster, dry_run: bool| {
        golive_backup_restore(
            io_here(),
            Some("trial"),
            Some(&file),
            sha,
            None,
            old_master,
            dry_run,
        )
    };
    let plan = restore(None, OldMaster::Needed, true).expect("the plan warns, it does not refuse");
    assert_eq!(plan.details["old_master"], "lost", "{plan:?}");
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.contains("none of the servers (1) and clusters (1)")),
        "{plan:?}"
    );
    let sha = plan.details["sha256"].as_str().expect("the digest");
    let f = restore(Some(sha), OldMaster::Needed, false).expect_err("nobody said it is lost");
    assert_eq!(f.kind, kinds::REFUSED, "{f:?}");
    assert!(f.message.contains("nothing was written"), "{f:?}");
    let done = restore(Some(sha), OldMaster::Lost, false).expect("the restore");
    assert!(done.done, "{done:?}");
    assert_eq!(done.result["rows"], 5);
}

/// X-DELTA-OPS-CMD-7: the typed plan of a restore of an export made by a build whose schema this one
/// does not know is refused in the plan, in the sentence the operator reads, and the confirm is too;
/// the new database holds no table afterwards (the restore used to write the tables and the rows
/// and let the next connect refuse the database).
#[test]
fn x_delta_ops_cmd_7_the_typed_restore_refuses_an_export_of_a_newer_schema_and_writes_nothing() {
    use azlin_proto::backup::{Export, TableDump, FORMAT};
    use azlin_proto::hrana::Value;
    let dir = tempfile::tempdir().unwrap();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let url = standin_in(&rt);
    let io_here = || {
        let (io, _, _) = io_in(dir.path());
        io.with_var("AZLIN_TURSO_URL", url.clone())
    };
    secrets_init(io_here(), Some("trial"), true).expect("secrets init");
    let export = Export {
        format: FORMAT.into(),
        env: "trial".into(),
        made_at: 1_760_000_000,
        tables: vec![
            two_drives(),
            TableDump::new(
                "schema_meta",
                ["id", "epoch", "version", "applied_at"]
                    .map(String::from)
                    .to_vec(),
                &[vec![
                    Value::Integer(1),
                    Value::Integer(super::super::schema::EPOCH),
                    Value::Integer(super::super::schema::VERSION + 1),
                    Value::Integer(1_760_000_000),
                ]],
            ),
        ],
    };
    let repo = dir.path().join("config").join("secrets");
    let sealed = sealed_here(io_here(), &repo, &export).expect("encrypted to the store");
    let file = dir.path().join("turso-trial-2026-11-06.azlb");
    std::fs::write(&file, sealed).unwrap();
    for dry_run in [true, false] {
        let f = golive_backup_restore(
            io_here(),
            Some("trial"),
            Some(&file),
            None,
            None,
            OldMaster::Needed,
            dry_run,
        )
        .expect_err("an export of a newer schema");
        assert_eq!(f.kind, kinds::REFUSED, "{f:?}");
        assert!(
            f.message.contains("update AzCtl/azctl first")
                && f.message.contains("nothing was written"),
            "{f:?}"
        );
    }
    let tables = rt.block_on(async {
        super::super::control::Ctl::with_token(&url, None, "trial")
            .client
            .query(
                "select count(*) as n from sqlite_master where type = 'table'",
                vec![],
            )
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("n"))
            .unwrap()
    });
    assert_eq!(tables, 0, "the new database holds no table of the export");
}

// ---- X-DELTA-OPS-CMD-1: `bucket sweep` holds the lease its row names -----------------------------------

/// `azctl bucket sweep <bucket>` through the run the CLI makes (`crate::run`) against a stand-in
/// control database. The command table's row names the lease `bucket-move`; the arm took none, so
/// a sweep paged the old copy of a move while a second operator's `--finish` purged it, then read
/// the emptied old copy and deleted the live destination's objects. The lease of a move that runs
/// now refuses the sweep ("held by another run"); once it ended, the sweep runs, finds nothing
/// pending, and gives its own lease back.
#[test]
fn x_delta_ops_cmd_1_bucket_sweep_is_refused_while_a_move_of_the_bucket_holds_its_lease() {
    use super::super::control::Ctl;
    use super::super::operation::{OpKind, Operation};
    let dir = tempfile::tempdir().unwrap();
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
    // the schema, the bucket (a sweep of a name that is no bucket is refused: "no bucket d-x"), and
    // the lease of another run: a `bucket move d-x --finish` that is running now
    let mover = rt.block_on(async {
        let ctl = Ctl::with_token(&url, None, "trial");
        ctl.apply_schema().await.unwrap();
        // plain rows: the sweep asks for the lease before it reads them
        for sql in [
            "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1.test', 'a key', 1)",
            "insert into buckets(name, block_id, quota_bytes, created_at) values('d-x', 1, 1073741824, 1)",
        ] {
            ctl.client.execute(sql, vec![]).await.unwrap();
        }
        Operation::begin(&ctl, OpKind::BucketMove, "d-x")
            .await
            .expect("the finish's lease")
    });
    let sweep = |what: &str| {
        let (io, out, err) = io_in(dir.path());
        let io = io.with_var("AZLIN_TURSO_URL", url.clone());
        let args = ["ctl", "--env", "trial", "bucket", "sweep", "d-x"];
        let code = crate::run(args.iter().map(|a| a.to_string()).collect(), io);
        (what.to_string(), code, out.text(), err.text())
    };
    let (what, code, out, err) = sweep("while the move holds the lease");
    assert_eq!(code, 1, "{what}: stdout {out:?} stderr {err:?}");
    assert!(
        err.contains("held by another run"),
        "{what}: the refusal names the holder: {err:?}"
    );
    rt.block_on(mover.end());
    let (what, code, out, err) = sweep("once the move ended");
    assert_eq!(code, 0, "{what}: stdout {out:?} stderr {err:?}");
    assert!(
        out.contains("no move whose sweep is pending"),
        "{what}: {out:?}"
    );
    // the sweep gave its own lease back: the next move of the bucket is not refused
    rt.block_on(async {
        let ctl = Ctl::with_token(&url, None, "trial");
        Operation::begin(&ctl, OpKind::BucketMove, "d-x")
            .await
            .expect("the sweep ended its lease")
            .end()
            .await;
    });
}

/// A trial database on a port of its own with its schema, and `azctl` run on it from a computer with
/// a keychain of its own.
struct Trial {
    dir: tempfile::TempDir,
    url: String,
    rt: tokio::runtime::Runtime,
}

impl Trial {
    fn new() -> Trial {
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
        let trial = Trial {
            dir: tempfile::tempdir().unwrap(),
            url,
            rt,
        };
        trial.rt.block_on(async {
            trial.ctl().apply_schema().await.unwrap();
        });
        trial
    }

    fn ctl(&self) -> super::super::control::Ctl {
        super::super::control::Ctl::with_token(&self.url, None, "trial")
    }

    /// One statement, written by somebody who can reach the database.
    fn sql(&self, sql: &str) {
        self.rt.block_on(async {
            let done = self.ctl().client.execute(sql, vec![]).await;
            done.unwrap_or_else(|e| panic!("{sql}: {e}"));
        });
    }

    /// Puts `key` as the map key of trial into the keychain of this computer.
    fn has_map_key(&self, key: &azlin_proto::placement::sign::MapKey) {
        let (io, _, _) = io_in(self.dir.path());
        let (_run, _entered) = crate::ctx::begin(io);
        super::super::keychain::set("trial/map-key", &key.entry()).expect("the key is kept");
    }

    /// `azctl --env trial --json` and `command`: its exit code, its output and its messages.
    fn azctl(&self, command: &[&str]) -> (i32, String, String) {
        let (io, out, err) = io_in(self.dir.path());
        let io = io.with_var("AZLIN_TURSO_URL", self.url.clone());
        let mut args = vec!["ctl", "--env", "trial", "--json"];
        args.extend(command);
        let code = crate::run(args.iter().map(|a| a.to_string()).collect(), io);
        (code, out.text(), err.text())
    }

    /// The document of `secrets status`, which cannot tell the tiers here, and why it cannot.
    fn status_without_tiers(&self) -> (serde_json::Value, String) {
        let (code, out, err) = self.azctl(&["secrets", "status"]);
        assert_eq!(code, 0, "stdout {out:?} stderr {err:?}");
        let doc: serde_json::Value = serde_json::from_str(out.trim())
            .unwrap_or_else(|e| panic!("one document on stdout ({e}): {out:?}"));
        assert_eq!(doc["issuer_year_complete"], false, "{doc}");
        let why = doc["issuer_tiers_error"]
            .as_str()
            .unwrap_or_else(|| panic!("the refusal is a field of the status: {doc}"))
            .to_string();
        (doc, why)
    }
}

/// A signed price that nothing vouches for.
const PLANTED_PRICE: &str = "insert into price_ladders(version, body, hash, key_gen, sig, created_at) values(7, '{}', 'not-a-hash', 0, 'not-a-signature', 0)";

/// A new computer: the database has servers, clusters and prices, and this keychain has none of the
/// keys that check them. `secrets status` is the command that has to say so, and it ended with the
/// first missing key. A price table that is gone is a line of it too.
#[test]
fn secrets_status_ends_with_a_report_and_names_each_missing_key() {
    let trial = Trial::new();
    trial.sql("insert into blocks(id, name, endpoint, box_pubkey, k, m, backend, created_at) values(1, 'b1', 'http://b1.test', 'x', 2, 1, 'local', 1)");
    trial.sql("insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(1, 1, 0, 'n1', 'x', 'x', '203.0.113.1:7000', 'https://n1.test', 1)");
    trial.sql(PLANTED_PRICE);
    let (doc, why) = trial.status_without_tiers();
    assert!(
        why.contains("no map key of trial") && why.contains("trial/map-key"),
        "{why}"
    );
    assert_eq!(doc["token_master"]["present"], false, "{doc}");
    let rows = doc["rows_error"].as_str().unwrap_or_default();
    assert!(rows.contains("no token master for trial"), "{doc}");
    assert_eq!(doc["node_trust"], serde_json::json!([]), "{doc}");
    assert_eq!(doc["block_secrets"], serde_json::json!([]), "{doc}");
    trial.sql("drop table price_ladders");
    let (_, why) = trial.status_without_tiers();
    assert!(
        why.contains("price_ladders") && why.contains("azctl schema apply"),
        "{why}"
    );
}

/// SCHEMA-MONEY2-19: when the keychain's map key is not the database's root, every signed price
/// ladder is refused, `ladder_tier_ids` answers a refusal, and `?` carried it out of `secrets
/// status` - the one diagnostic that would show why (the generations, the node tokens, the chain)
/// was gone. Only `secrets issuer-keys` needs the tiers: the status says it as a field, shows
/// the issuer year as not complete (unknown is not complete), and the rest stands.
#[test]
fn x_delta_schema_money2_19_secrets_status_reports_refused_ladders_as_a_field_not_a_failure() {
    let trial = Trial::new();
    trial.sql(PLANTED_PRICE);
    // a store of this computer's own, so `issuer-keys` reaches the tiers (no stored keys yet), and a
    // map key that did not sign the row
    let (code, out, err) = trial.azctl(&["secrets", "init", "--local"]);
    assert_eq!(code, 0, "stdout {out:?} stderr {err:?}");
    trial.has_map_key(&azlin_proto::placement::fixture::map_key(0));
    let (doc, why) = trial.status_without_tiers();
    assert!(
        why.contains("1 signed price ladder row(s) do not verify") && why.contains("version 7"),
        "{why}"
    );
    // the rest of the status stands: the diagnostic is there
    assert!(doc["generations"].is_array(), "{doc}");
    assert!(doc["token_master"].is_object(), "{doc}");
    // and `issuer-keys`, which needs the tiers, still refuses (a plan: it changes nothing)
    let (code, out, err) = trial.azctl(&["secrets", "issuer-keys", "--dry-run"]);
    assert_eq!(
        code, 1,
        "the keys of unknown tiers are not made: {out:?} {err:?}"
    );
    assert!(
        format!("{out}{err}").contains("do not verify with this environment's key chain"),
        "{out} {err}"
    );
}
