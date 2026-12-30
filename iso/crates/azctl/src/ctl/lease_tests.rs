//! The lease of a command's row is taken by the command's ADMISSION, before its arm runs, and given
//! back when the run is over, on every path (ARCH29 C5b; X-DELTA-OPS-CMD-1).
//!
//! The row `destructive("bucket sweep").lease("bucket-move")` named a lease for a year and its arm
//! took none: nothing tied the table's name to the arm's code, and the pair test that existed
//! compared the table's names with the kinds of run. Now the admission ([`admit_cli`], the typed
//! `call`) takes it and hands the arm the run ([`Admitted::op`]); the tests here enter through the
//! functions production calls - `crate::run` for the command line, `admit_cli` for the admission
//! alone - against a stand-in control database that is WATCHED: each request it serves is
//! recorded with the lease rows that stood when it arrived, so "the command worked under its lease"
//! is read off the database and not off the code.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use azlin_proto::args;
use clap::CommandFactory;

use super::command_spec::{admit_cli, spec_of, Admitted, DocKind, LeaseMode, COMMANDS, TYPED};
use super::control::Ctl;
use super::test_io::Captured;
use crate::ctx::Io;

/// What the control database held when a request reached it.
struct Glimpse {
    /// The request's body: its statements, as the client sent them.
    sql: String,
    /// The lease rows that stood when it arrived.
    leases: Vec<String>,
}

/// The names of the lease rows of `db` now, asked through a request of its own (the stand-in's
/// only door); none when it has no such table yet.
fn leases_of(db: &crate::localdb::Standin) -> Vec<String> {
    let body = br#"{"baton":null,"requests":[{"type":"execute","stmt":{"sql":"select name from leases order by name"}},{"type":"close"}]}"#;
    let reply = db.handle("POST", "/v2/pipeline", None, body);
    let answer: serde_json::Value = serde_json::from_slice(&reply.body).unwrap_or_default();
    answer["results"][0]["response"]["result"]["rows"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|r| r[0]["value"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// One command's run: how it ended, what it said, and what the database held at each request it
/// made.
struct Ran {
    code: i32,
    out: String,
    err: String,
    glimpses: Vec<Glimpse>,
}

impl Ran {
    /// Whether some request of the run that is no lease statement reached the database while the
    /// lease `name` stood: the command worked under it.
    fn worked_under(&self, name: &str) -> bool {
        self.glimpses
            .iter()
            .any(|g| !g.sql.contains("leases") && g.leases.iter().any(|l| l == name))
    }

    /// Whether the run read or wrote anything but its own lease and the schema's version.
    fn did_work(&self, what: &str) -> bool {
        self.glimpses.iter().any(|g| g.sql.contains(what))
    }

    fn said(&self) -> String {
        format!(
            "exit {}, stdout {:?}, stderr {:?}, {} requests",
            self.code,
            self.out,
            self.err,
            self.glimpses.len()
        )
    }
}

/// An admission and the run it was made in: what [`World::admission`] gives back, to be ended
/// with [`World::end`].
struct Admission {
    result: anyhow::Result<Admitted>,
    // the run's context stays this thread's until the admission is ended
    _run: Arc<crate::ctx::Run>,
    _entered: crate::ctx::Entered,
}

/// A stand-in control database with the schema applied, served for the commands of a test, and
/// watched: every pipeline request is recorded with the lease rows that stood when it arrived.
struct World {
    rt: tokio::runtime::Runtime,
    url: String,
    dir: tempfile::TempDir,
    seen: Arc<Mutex<Vec<Glimpse>>>,
    /// Whether the schema was applied: a new database has no `leases` table to read.
    schema: bool,
    /// The token master in the keychain of every run ([`World::signed`]).
    master: Option<String>,
}

impl World {
    /// The database with the schema and `rows` (plain statements: this setup holds no token master
    /// to seal a block's key or sign a bucket with).
    fn new(rows: &[&str]) -> World {
        World::with_schema(rows, true)
    }

    /// [`World::new`] with a token master in the keychain and `rows` signed by it: azctl takes a
    /// cluster or a server only from a row with our signature.
    fn signed(rows: &[&str]) -> World {
        let mut world = World::new(rows);
        world.master = Some(azlin_proto::master::MasterKey::new(0, [3; 32]).entry());
        let (io, _out, _err) = world.io();
        let (run, entered) = crate::ctx::begin(io);
        world
            .rt
            .block_on(super::faulty_db_tests::sign_rows(&world.ctl()));
        drop((entered, run));
        world
    }

    /// A new database: no tables at all, as the one a disaster restore goes into.
    fn bare() -> World {
        World::with_schema(&[], false)
    }

    fn with_schema(rows: &[&str], schema: bool) -> World {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let seen: Arc<Mutex<Vec<Glimpse>>> = Arc::default();
        let url = rt.block_on({
            let seen = seen.clone();
            async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                let db = Arc::new(crate::localdb::Standin::open(None, None).unwrap());
                let handler = Arc::new(
                    move |method: &str, path: &str, auth: Option<&str>, body: &[u8]| {
                        if method == "POST" && path.starts_with("/v2/pipeline") {
                            seen.lock().unwrap().push(Glimpse {
                                sql: String::from_utf8_lossy(body).into_owned(),
                                leases: leases_of(&db),
                            });
                        }
                        db.handle(method, path, auth, body)
                    },
                );
                tokio::spawn(crate::localdb::serve_with(listener, handler));
                format!("libsql://{addr}?tls=0")
            }
        });
        let world = World {
            rt,
            url,
            dir: tempfile::tempdir().unwrap(),
            seen,
            schema,
            master: None,
        };
        world.rt.block_on(async {
            let ctl = world.ctl();
            if schema {
                ctl.apply_schema().await.unwrap();
            }
            for sql in rows {
                ctl.client.execute(sql, vec![]).await.unwrap();
            }
        });
        world
    }

    fn ctl(&self) -> Ctl {
        Ctl::with_token(&self.url, None, "trial")
    }

    /// A run whose configuration and keychain live in this world's folder and whose control
    /// database is the stand-in.
    fn io(&self) -> (Io, Captured, Captured) {
        let (out, err) = (Captured::default(), Captured::default());
        let mut io = Io::new(out.clone(), err.clone())
            .with_var("AZLIN_CONFIG_DIR", self.dir.path().join("config"))
            .with_var("AZLIN_KEYCHAIN", "file")
            .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
            .with_var("AZLIN_DEV_STATE", self.dir.path().join("dev"))
            .with_var("AZLIN_TURSO_URL", self.url.clone());
        if let Some(master) = &self.master {
            io = io.with_var("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master.clone());
        }
        (io, out, err)
    }

    /// `azctl --env trial <args>` through `crate::run`, the function the command line and AzCtl
    /// call: its exit code, what it said, and what the database held at each of its requests.
    fn run(&self, args: &[&str]) -> Ran {
        self.run_with(&[], args)
    }

    /// [`World::run`] with variables of its own: `AZLIN_SECRET_<NAME>` stands in for a keychain entry.
    fn run_with(&self, vars: &[(&str, String)], args: &[&str]) -> Ran {
        let (mut io, out, err) = self.io();
        for (k, v) in vars {
            io = io.with_var(*k, v.clone());
        }
        let mut argv: Vec<String> = ["ctl", "--env", "trial"].map(String::from).into();
        argv.extend(args.iter().map(|a| a.to_string()));
        self.seen.lock().unwrap().clear();
        let code = crate::run(argv, io);
        let glimpses = std::mem::take(&mut *self.seen.lock().unwrap());
        Ran {
            code,
            out: out.text(),
            err: err.text(),
            glimpses,
        }
    }

    /// The admission of `azctl --env trial <args>` ([`admit_cli`]) and nothing else: no arm runs.
    fn admission(&self, args: &[&str]) -> Admission {
        let (io, _out, _err) = self.io();
        let (run, entered) = crate::ctx::begin(io);
        let mut argv = vec!["azctl", "--env", "trial"];
        argv.extend(args);
        let matches = crate::ctl::Cli::command()
            .try_get_matches_from(argv)
            .expect("parses");
        let result = self
            .rt
            .block_on(admit_cli(&matches, &Some("trial".to_string()), true));
        Admission {
            result,
            _run: run,
            _entered: entered,
        }
    }

    /// The run is over: its lease goes back, as `main` and the typed `call` give it back.
    fn end(&self, admission: Admission) {
        if let Ok(admitted) = admission.result {
            self.rt.block_on(admitted.end());
        }
    }

    /// The names of the lease rows now.
    fn leases(&self) -> Vec<String> {
        if !self.schema {
            return Vec::new();
        }
        self.rt.block_on(async {
            self.ctl()
                .client
                .query("select name from leases order by name", vec![])
                .await
                .unwrap()
                .iter()
                .map(|r| r.str("name"))
                .collect()
        })
    }

    /// Another run holds the lease `name` (for 15 minutes): what a run that is still going leaves
    /// in the database.
    fn hold(&self, name: &str, holder: &str) {
        self.rt.block_on(async {
            let taken = azlin_proto::lease::take(&self.ctl().client, name, holder, 900)
                .await
                .unwrap();
            assert!(
                matches!(taken, azlin_proto::lease::Taken::Ours(_)),
                "{taken:?}"
            );
        });
    }

    /// The other run is over: its lease row is gone.
    fn release(&self, name: &str) {
        self.rt.block_on(async {
            self.ctl()
                .client
                .execute("delete from leases where name = ?", args![name])
                .await
                .unwrap();
        });
    }

    /// Who holds the lease `name`.
    fn holder(&self, name: &str) -> String {
        self.rt.block_on(async {
            self.ctl()
                .client
                .query("select holder from leases where name = ?", args![name])
                .await
                .unwrap()
                .first()
                .map(|r| r.str("holder"))
                .unwrap()
        })
    }

    /// When the lease `name` ends, by the database's clock.
    fn until(&self, name: &str) -> i64 {
        self.rt.block_on(async {
            self.ctl()
                .client
                .query("select until from leases where name = ?", args![name])
                .await
                .unwrap()
                .first()
                .map(|r| r.i64("until"))
                .unwrap()
        })
    }

    /// The refusal of a second run of a command whose lease `name` another run holds: it names the
    /// lease, the holder and the end, and the run made no request that reads or writes `work` (the
    /// arm did not start beside a lease its run did not hold).
    fn assert_refused(&self, args: &[&str], name: &str, work: &[&str]) {
        let holder = "ctl:rival:l_1";
        self.hold(name, holder);
        let until = self.until(name);
        let again = self.run(args);
        assert_eq!(again.code, 1, "{}", again.said());
        let want = format!(
            "{name} is held by another run ({holder}) until {}",
            azlin_proto::time::rfc3339(until)
        );
        assert!(
            again.err.contains(&want),
            "the refusal names the lease, the holder and the end ({want}): {}",
            again.said()
        );
        for what in work {
            assert!(
                !again.did_work(what),
                "the arm ran beside a lease its run did not hold (`{what}`): {}",
                again.said()
            );
        }
        // the other run's lease stands, and the refused run left none of its own
        assert_eq!(self.leases(), [name], "{}", again.said());
    }
}

/// The rows a bucket needs: its block, and the bucket itself.
const BUCKET: &[&str] = &[
    "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1.test', 'a key', 1)",
    "insert into buckets(name, block_id, quota_bytes, created_at) values('d-x', 1, 1073741824, 1)",
];

/// [`BUCKET`] and a second block to move it to.
const BUCKET_AND_BLOCK: &[&str] = &[
    "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1.test', 'a key', 1)",
    "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(2, 'b2', 'http://b2.test', 'a key', 1)",
    "insert into buckets(name, block_id, quota_bytes, created_at) values('d-x', 1, 1073741824, 1)",
];

/// One command line of a row of the table that names a lease, and the lease its admission takes:
/// the rows whose arms the admission serves. `every_leased_row_...` (once every row is here) holds
/// this list to the table; `operation_tests` reads the kinds of run off it.
pub(super) struct Leased {
    /// The row's path in the command table.
    pub(super) row: &'static str,
    /// The command line after `azctl --env trial`.
    pub(super) argv: &'static [&'static str],
    /// The lease the admission takes: the row's lease name and what it is keyed by.
    pub(super) lease: &'static str,
}

pub(super) const LEASED: &[Leased] = &[
    Leased {
        row: "backup restore",
        argv: &[
            "backup",
            "restore",
            "--from",
            "export.azlb",
            "--into-env",
            "trial",
        ],
        lease: "restore:database",
    },
    Leased {
        row: "kit restore",
        argv: &["kit", "restore"],
        lease: "restore:database",
    },
    Leased {
        row: "offsite restore",
        argv: &["offsite", "restore", "--node", "n1"],
        lease: "restore:server:n1",
    },
    Leased {
        row: "meta skip",
        argv: &["meta", "skip", "50", "--yes"],
        lease: "restore:log:eu1",
    },
    Leased {
        row: "meta retry",
        argv: &["meta", "retry", "50", "--yes"],
        lease: "restore:log:eu1",
    },
    Leased {
        row: "rollout start",
        argv: &["rollout", "start", "v2", "--yes"],
        lease: "rollout",
    },
    Leased {
        row: "secrets rotate",
        argv: &["secrets", "rotate", "token-master", "--yes"],
        lease: "token-master",
    },
    Leased {
        row: "site drain",
        argv: &["site", "drain", "dc-a", "--move"],
        lease: "site-drain:dc-a",
    },
    Leased {
        row: "node replace",
        argv: &["node", "replace", "n1", "7"],
        lease: "node-replace:n1",
    },
    Leased {
        row: "node move",
        argv: &["node", "move", "n1", "7"],
        lease: "node-provision:n1",
    },
    Leased {
        row: "node provision",
        argv: &["node", "provision", "7", "--block", "b1", "--slot", "0"],
        lease: "node-provision:n7",
    },
    Leased {
        row: "block rekey",
        argv: &["block", "rekey", "b1"],
        lease: "block-rekey:b1",
    },
    Leased {
        row: "bucket sweep",
        argv: &["bucket", "sweep", "d-x"],
        lease: "bucket-move:d-x",
    },
    Leased {
        row: "bucket move",
        argv: &["bucket", "move", "d-x", "--to", "b2"],
        lease: "bucket-move:d-x",
    },
];

// ---- bucket sweep (X-DELTA-OPS-CMD-1) -------------------------------------------------------------

/// X-DELTA-OPS-CMD-1, the admission: `bucket sweep d-x` holds `bucket-move:d-x` as soon as it is
/// ADMITTED - before any arm of `run()` exists to take it - and the one who admitted it gives it
/// back. The row named the lease and the arm took none; then the arm took it by hand (the point fix
/// b8fb57275); now nothing but the table decides, so a new arm cannot forget it. Red on the old
/// code: `admit_cli` answered `()` and took no lease, so the lease row is not there after it.
#[test]
fn x_delta_ops_cmd_1_the_sweeps_lease_is_taken_by_its_admission_before_any_arm_runs() {
    let w = World::new(BUCKET);
    let admission = w.admission(&["bucket", "sweep", "d-x"]);
    let admitted = admission.result.as_ref().expect("admitted");
    assert_eq!(
        w.leases(),
        ["bucket-move:d-x"],
        "nothing of the command has run, and its lease stands"
    );
    assert!(admitted.op().is_some(), "the arm is handed the run");
    assert!(admitted.held().is_ok());
    w.end(admission);
    assert!(
        w.leases().is_empty(),
        "the lease goes back when the run is over"
    );
}

/// X-DELTA-OPS-CMD-1, the production entry point: `azctl bucket sweep d-x` through `crate::run`
/// against a watched control database. While the command works the lease row stands (a request of
/// the run that is no lease statement saw it), it is gone when the run ended, and a second run
/// while another holds it is refused naming the lease, the holder and the end - before the arm read
/// a bucket. Red when the row's lease is not taken: the arm asks the admission for the run
/// (`Admitted::held`) and finds none, so the run exits 1 and the first assertion fails.
#[test]
fn x_delta_ops_cmd_1_a_bucket_sweep_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::new(BUCKET);
    let ran = w.run(&["bucket", "sweep", "d-x"]);
    assert_eq!(ran.code, 0, "{}", ran.said());
    assert!(
        ran.out.contains("no move whose sweep is pending"),
        "{}",
        ran.said()
    );
    assert!(
        ran.worked_under("bucket-move:d-x"),
        "the sweep read the database without its lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the lease is given back: {}",
        ran.said()
    );
    w.assert_refused(
        &["bucket", "sweep", "d-x"],
        "bucket-move:d-x",
        &["from buckets"],
    );
}

// ---- bucket move ---------------------------------------------------------------------------------

/// `bucket move` through `crate::run`, in both of its runs (the move itself and its `--finish`):
/// the lease `bucket-move:d-x` stands while the command works - the arm read the bucket's row under
/// it - it is given back when the run FAILED (no token master here: the move stops after it read the
/// rows), and a second run while another holds it is refused naming the holder and the end, before
/// the arm read a row. Its plan holds none. The hand `Operation::begin` of `bucket_move_action` and
/// `bucket_finish_action` is gone; the arm calls the `_held` forms with the admission's run, and
/// `Admitted::held` refuses an admission that took none. Red on the old code: the admission took no
/// lease for `bucket move`, so the arm's `held()` finds none and the run exits 1 without reading the
/// bucket.
#[test]
fn c5b_a_bucket_move_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::signed(BUCKET_AND_BLOCK);
    for (what, argv) in [
        ("a move", &["bucket", "move", "d-x", "--to", "b2"][..]),
        (
            "its finish",
            &["bucket", "move", "d-x", "--to", "b2", "--finish"][..],
        ),
    ] {
        let ran = w.run(argv);
        assert_eq!(ran.code, 1, "{what}: {}", ran.said());
        assert!(
            ran.did_work("from buckets"),
            "{what}: the arm never read the bucket: {}",
            ran.said()
        );
        assert!(
            ran.worked_under("bucket-move:d-x"),
            "{what}: the arm read the database without its lease: {}",
            ran.said()
        );
        assert!(
            w.leases().is_empty(),
            "{what}: the failed run kept its lease: {}",
            ran.said()
        );
        w.assert_refused(argv, "bucket-move:d-x", &["from buckets", "from blocks"]);
        w.release("bucket-move:d-x");
    }
    // a plan reads and holds nothing
    let plan = w.run(&["bucket", "move", "d-x", "--to", "b2", "--dry-run"]);
    assert_eq!(plan.code, 0, "{}", plan.said());
    assert!(
        !plan
            .glimpses
            .iter()
            .any(|g| g.leases.iter().any(|l| l == "bucket-move:d-x")),
        "a plan held the lease: {}",
        plan.said()
    );
}

/// The admission of every row that is served so far takes the lease its row names before any arm
/// runs, on what the row is keyed by, and gives it back when it is ended: `Admitted::op` is the run
/// the arm is handed. (The whole table, once every row is here: `every_leased_row_...`.)
#[test]
fn c5b_the_admission_of_a_leased_row_holds_its_lease_before_any_arm_runs() {
    for l in LEASED {
        let w = World::new(BUCKET_AND_BLOCK);
        let admission = w.admission(l.argv);
        let admitted = admission
            .result
            .as_ref()
            .unwrap_or_else(|e| panic!("{}: {e:#}", l.row));
        assert_eq!(
            w.leases(),
            [l.lease],
            "{}: nothing of the command has run, and its lease stands",
            l.row
        );
        assert!(
            admitted.op().is_some(),
            "{}: the arm is handed the run",
            l.row
        );
        w.end(admission);
        assert!(w.leases().is_empty(), "{}: the lease goes back", l.row);
    }
}

// ---- block rekey ---------------------------------------------------------------------------------

/// `block rekey b1` through `crate::run`: the lease `block-rekey:b1` stands while the command works
/// (the arm read the block's row under it), it is given back when the run FAILED (the new key
/// cannot be sealed: this keychain holds no key of the block), and a second run while another holds
/// it is refused naming the holder and the end, before the arm read the block. Its plan holds none.
/// The hand `Operation::begin` of `Ctl::block_rekey` is gone from the arm's path: the arm calls
/// `block_rekey_under` with the admission's run (a replace that re-keys the blocks of the node it
/// fences still goes through `block_rekey`, which takes the same row's lease by `within`). Red on the
/// old code: with no lease taken by the admission the arm's `held()` finds none and the run exits 1
/// before it reads the block.
#[test]
fn c5b_a_block_rekey_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::signed(BUCKET);
    let argv = ["block", "rekey", "b1"];
    let ran = w.run(&argv);
    assert_eq!(ran.code, 1, "{}", ran.said());
    assert!(
        ran.did_work("from blocks"),
        "the arm never read the block: {}",
        ran.said()
    );
    assert!(
        ran.worked_under("block-rekey:b1"),
        "the arm read the database without its lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the failed run kept its lease: {}",
        ran.said()
    );
    w.assert_refused(&argv, "block-rekey:b1", &["from blocks"]);
    w.release("block-rekey:b1");
    let plan = w.run(&["block", "rekey", "b1", "--dry-run"]);
    assert_eq!(plan.code, 0, "{}", plan.said());
    assert!(
        !plan
            .glimpses
            .iter()
            .any(|g| g.leases.iter().any(|l| l == "block-rekey:b1")),
        "a plan held the lease: {}",
        plan.said()
    );
}

// ---- node provision ------------------------------------------------------------------------------

/// `node provision 7 --block b1 --slot 0` through `crate::run`: the lease `node-provision:n7` (the
/// node's name as the run derives it: `--name`, else the virtual server's, else `n<server>`) stands
/// while the command works - the arm read the block's row under it - it is given back when the run
/// FAILED (no provider is configured here), and a second run while another holds it is refused
/// naming the holder and the end, before the arm read the block. The hand `begin_unless_plan` of
/// `fleet::provision` is gone from the arm's path: the arm calls `provision_held` with the
/// admission's run (`overflow up` still provisions each node of its block through `provision`, which
/// takes the same row's lease by `within`). Red on the old code: with no lease taken by the admission
/// the first assertion on the lease fails (the arm read the block with no lease standing).
#[test]
fn c5b_a_node_provision_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::new(BUCKET);
    let argv = ["node", "provision", "7", "--block", "b1", "--slot", "0"];
    let ran = w.run(&argv);
    assert_eq!(ran.code, 1, "{}", ran.said());
    assert!(
        ran.did_work("from blocks"),
        "the arm never read the block: {}",
        ran.said()
    );
    assert!(
        ran.worked_under("node-provision:n7"),
        "the arm read the database without its lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the failed run kept its lease: {}",
        ran.said()
    );
    w.assert_refused(&argv, "node-provision:n7", &["from blocks"]);
    w.release("node-provision:n7");
    // the node's name is the one the run derives: `--name` decides it, and a virtual server's own
    // name is the node's when `--create` is given
    let named = w.admission(&[
        "node",
        "provision",
        "7",
        "--block",
        "b1",
        "--slot",
        "0",
        "--name",
        "edge-a",
    ]);
    assert!(named.result.is_ok());
    assert_eq!(w.leases(), ["node-provision:edge-a"]);
    w.end(named);
    let created = w.admission(&[
        "node",
        "provision",
        "vm-1",
        "--block",
        "b1",
        "--slot",
        "0",
        "--create",
        "cx22",
    ]);
    assert!(created.result.is_ok());
    assert_eq!(w.leases(), ["node-provision:vm-1"]);
    w.end(created);
    // its plan holds none
    let mut plan_argv = argv.to_vec();
    plan_argv.push("--dry-run");
    let plan = w.run(&plan_argv);
    assert!(
        !plan
            .glimpses
            .iter()
            .any(|g| g.leases.iter().any(|l| l == "node-provision:n7")),
        "a plan held the lease: {}",
        plan.said()
    );
}

// ---- node move -----------------------------------------------------------------------------------

/// `node move n1 7` through `crate::run`: the lease `node-provision:n1` (the node's own, shared
/// with `node provision`: the finish of a stopped provision is a move of the same node) stands
/// while the command works - the arm read the node's row under it - it is given back when the run
/// FAILED (this database has no node n1), and a second run while another holds it is refused naming
/// the holder and the end, before the arm read the node. Its plan holds none. The hand
/// `begin_unless_plan` of `sites::node_move` is gone from the arm's path: the arm calls
/// `node_move_held` with the admission's run. Red on the old code: with no lease taken by the
/// admission the first assertion on the lease fails.
#[test]
fn c5b_a_node_move_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::new(BUCKET);
    let argv = ["node", "move", "n1", "7"];
    let ran = w.run(&argv);
    assert_eq!(ran.code, 1, "{}", ran.said());
    assert!(
        ran.did_work("from nodes"),
        "the arm never read the node: {}",
        ran.said()
    );
    assert!(
        ran.worked_under("node-provision:n1"),
        "the arm read the database without its lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the failed run kept its lease: {}",
        ran.said()
    );
    w.assert_refused(&argv, "node-provision:n1", &["from nodes"]);
    w.release("node-provision:n1");
    let mut plan_argv = argv.to_vec();
    plan_argv.push("--dry-run");
    let plan = w.run(&plan_argv);
    assert!(
        !plan
            .glimpses
            .iter()
            .any(|g| g.leases.iter().any(|l| l == "node-provision:n1")),
        "a plan held the lease: {}",
        plan.said()
    );
}

// ---- node replace --------------------------------------------------------------------------------

/// `node replace n1 7` through `crate::run`: the lease `node-replace:<old>` stands while the command
/// works - the arm read the old node's row under it - it is given back when the run FAILED (this
/// database has no node n1), and a second run while another holds it is refused naming the holder
/// and the end, before the arm read the node: two operators never remove, re-key and provision into
/// one slot at once. Its plan holds none. The hand `begin_unless_plan` of `fleet::replace` is gone
/// from the arm's path: the arm calls `replace_held` with the admission's run. Red on the old code:
/// with no lease taken by the admission the first assertion on the lease fails.
#[test]
fn c5b_a_node_replace_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::new(BUCKET);
    let argv = ["node", "replace", "n1", "7"];
    let ran = w.run(&argv);
    assert_eq!(ran.code, 1, "{}", ran.said());
    assert!(
        ran.did_work("from nodes"),
        "the arm never read the node: {}",
        ran.said()
    );
    assert!(
        ran.worked_under("node-replace:n1"),
        "the arm read the database without its lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the failed run kept its lease: {}",
        ran.said()
    );
    w.assert_refused(&argv, "node-replace:n1", &["from nodes"]);
    w.release("node-replace:n1");
    let mut plan_argv = argv.to_vec();
    plan_argv.push("--dry-run");
    let plan = w.run(&plan_argv);
    assert!(
        !plan
            .glimpses
            .iter()
            .any(|g| g.leases.iter().any(|l| l == "node-replace:n1")),
        "a plan held the lease: {}",
        plan.said()
    );
}

// ---- site drain ----------------------------------------------------------------------------------

/// `site drain dc-a --move` through `crate::run`: the lease `site-drain:dc-a` stands while the command
/// works - the arm read the site's row under it - it is given back when the run FAILED (this
/// database has no site dc-a), and a second run while another holds it is refused naming the holder
/// and the end, before the arm read the site. A drain that only plans - `--dry-run`, or neither
/// `--move` nor `--finish`, which the run itself treats as a plan - holds none: the rule is one
/// function (`sites::drain_is_plan`) that the arm and the lease both ask. The hand
/// `begin_unless_plan` of `sites::drain` is gone from the arm's path: the arm calls `drain_held` with
/// the admission's run (the bucket moves of a drain still take their own leases through the row
/// `bucket move`). Red on the old code: with no lease taken by the admission the first assertion on
/// the lease fails.
#[test]
fn c5b_a_site_drain_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::new(BUCKET);
    let argv = ["site", "drain", "dc-a", "--move"];
    let ran = w.run(&argv);
    assert_eq!(ran.code, 1, "{}", ran.said());
    assert!(
        ran.did_work("from sites"),
        "the arm never read the site: {}",
        ran.said()
    );
    assert!(
        ran.worked_under("site-drain:dc-a"),
        "the arm read the database without its lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the failed run kept its lease: {}",
        ran.said()
    );
    w.assert_refused(&argv, "site-drain:dc-a", &["from sites"]);
    w.release("site-drain:dc-a");
    for plan_argv in [
        &["site", "drain", "dc-a"][..],
        &["site", "drain", "dc-a", "--move", "--dry-run"][..],
        &["site", "drain", "dc-a", "--finish", "--dry-run"][..],
    ] {
        let plan = w.run(plan_argv);
        assert!(
            !plan
                .glimpses
                .iter()
                .any(|g| g.leases.iter().any(|l| l == "site-drain:dc-a")),
            "{plan_argv:?}: a plan held the lease: {}",
            plan.said()
        );
    }
}

// ---- secrets rotate ------------------------------------------------------------------------------

/// `secrets rotate token-master --yes` through `crate::run`: the lease `token-master` (one rotation
/// at a time for the environment, and none beside a rollout) stands while the command works - it read
/// the master's generations under it, which it used to read BEFORE taking the lease, so a rotation
/// could start from a master another run had just retired - it is given back when the run FAILED (no
/// secrets store to hand the new master over from), and a second run while another holds it is
/// refused naming the holder and the end, before the arm read a generation. `node-admin`, which
/// rotates a node's own token, holds no such lease: the row is keyed by what is rotated. The
/// plan holds none. Both hand `Operation::begin`s of `secrets.rs` (the rotation and the finish of an
/// interrupted one) are gone from the arm's path: it calls `rotate_admitted` with the admission's
/// run. Red on the old code: with no lease taken by the admission the first assertion on the lease
/// fails (the generations were read with no lease standing).
#[test]
fn c5b_a_token_master_rotation_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::new(BUCKET);
    let master = azlin_proto::master::MasterKey::new(0, [3; 32]).entry();
    let vars = [("AZLIN_SECRET_TRIAL_TOKEN_MASTER", master)];
    let argv = ["secrets", "rotate", "token-master", "--yes"];
    let ran = w.run_with(&vars, &argv);
    assert_eq!(ran.code, 1, "{}", ran.said());
    assert!(
        ran.did_work("from master_generations"),
        "the rotation never read the generations: {}",
        ran.said()
    );
    assert!(
        ran.worked_under("token-master"),
        "the rotation read the database without its lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the failed run kept its lease: {}",
        ran.said()
    );
    w.hold("token-master", "ctl:rival:l_1");
    let until = w.until("token-master");
    let again = w.run_with(&vars, &argv);
    assert_eq!(again.code, 1, "{}", again.said());
    let want = format!(
        "token-master is held by another run (ctl:rival:l_1) until {}",
        azlin_proto::time::rfc3339(until)
    );
    assert!(again.err.contains(&want), "{}", again.said());
    assert!(
        !again.did_work("from master_generations"),
        "the rotation read beside a lease it did not hold: {}",
        again.said()
    );
    assert_eq!(w.leases(), ["token-master"], "{}", again.said());
    w.release("token-master");
    // the plan holds none
    let plan = w.run_with(&vars, &["secrets", "rotate", "token-master", "--dry-run"]);
    assert!(
        !plan
            .glimpses
            .iter()
            .any(|g| g.leases.iter().any(|l| l == "token-master")),
        "a plan held the lease: {}",
        plan.said()
    );
    // a rotation of another name is no rotation of the token master: no lease
    let admission = w.admission(&["secrets", "rotate", "node-admin", "--all"]);
    assert!(admission.result.as_ref().expect("admitted").op().is_none());
    assert!(w.leases().is_empty());
    w.end(admission);
}

// ---- rollout start and rollback --------------------------------------------------------------------

/// `rollout start v2 --yes` through `crate::run`: the lease `rollout` (one rollout at a time for the
/// environment, and none beside a token-master rotation) stands while the command works - the arm
/// read the halt flag under it - it is given back when the run FAILED (no token master here, after
/// the plan), and a second run while another holds it is refused naming the holder and the end,
/// before the arm read the halt flag. Its plan holds none. The hand `Operation::begin` of
/// `release::rollout` is gone from the arm's path: the arm calls `rollout_held` with the admission's
/// run, so the generations and the plan are read under the lease and not before it. Red on the old
/// code: with no lease taken by the admission the first assertion on the lease fails.
#[test]
fn c5b_a_rollout_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::new(BUCKET);
    let argv = ["rollout", "start", "v2", "--yes"];
    let ran = w.run(&argv);
    assert_eq!(ran.code, 1, "{}", ran.said());
    assert!(
        ran.did_work("from node_config"),
        "the arm never read the halt flag: {}",
        ran.said()
    );
    assert!(
        ran.worked_under("rollout"),
        "the arm read the database without its lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the failed run kept its lease: {}",
        ran.said()
    );
    w.assert_refused(&argv, "rollout", &["from node_config"]);
    w.release("rollout");
    let plan = w.run(&["rollout", "start", "v2", "--dry-run"]);
    assert!(
        !plan
            .glimpses
            .iter()
            .any(|g| g.leases.iter().any(|l| l == "rollout")),
        "a plan held the lease: {}",
        plan.said()
    );
}

/// `rollback v1` takes the lease of the rollout it is the way out of OVER, and only after it was
/// confirmed: a rollback that is declined (nothing answers its question here, and `--yes` did not)
/// leaves the rollout's lease with the rollout, where an admission that took it over first would
/// have stopped the rollout for nothing. With `--yes` it takes the lease (over, when a rollout holds
/// it), works under it (the audit row of the rollback is written while it stands), and gives it
/// back. Red on the pre-confirmation design this test fixes: a take-over by the admission makes the
/// first assertion fail, the rival's lease is gone before the question.
#[test]
fn c5b_a_rollback_takes_the_lease_over_after_its_confirmation_and_not_before() {
    let w = World::signed(BUCKET);
    w.hold("rollout", "ctl:rollout:l_1");
    // declined: the question is not answered, and the rollout keeps its lease
    let declined = w.run(&["rollback", "v1"]);
    assert_ne!(declined.code, 0, "{}", declined.said());
    assert_eq!(
        w.holder("rollout"),
        "ctl:rollout:l_1",
        "a declined rollback took the rollout's lease over: {}",
        declined.said()
    );
    // confirmed, no rollout running: it takes the lease, works under it, and gives it back
    w.release("rollout");
    let ran = w.run(&["rollback", "v1", "--yes"]);
    assert_eq!(ran.code, 0, "{}", ran.said());
    assert!(
        ran.worked_under("rollout"),
        "the rollback wrote without the lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the rollback kept the lease: {}",
        ran.said()
    );
    // confirmed, a rollout running: it takes the lease OVER (the rollout's row is the rollback's,
    // and gone with it) instead of waiting for the rollout it is the way out of
    w.hold("rollout", "ctl:rollout:l_1");
    let over = w.run(&["rollback", "v1", "--yes"]);
    assert_eq!(over.code, 0, "{}", over.said());
    assert!(
        w.leases().is_empty(),
        "the rollout's lease was not taken over: {}",
        over.said()
    );
    // a plan holds none, and takes nothing over
    w.hold("rollout", "ctl:rollout:l_2");
    let plan = w.run(&["rollback", "v1", "--dry-run"]);
    assert_eq!(plan.code, 0, "{}", plan.said());
    assert_eq!(w.holder("rollout"), "ctl:rollout:l_2", "{}", plan.said());
}

// ---- offsite restore -----------------------------------------------------------------------------

/// `offsite restore --node n1` and its `--wait` through `crate::run`: the lease
/// `restore:server:n1` (one restore of a server at a time) stands while the command works - the arm
/// read the node's row under it - it is given back when the run FAILED (this database has no node
/// n1), and a second run while another holds it is refused naming the holder and the end, before the
/// arm read the node. The hand `Operation::begin` of `offsite::restore` is gone from the arm's path:
/// the arm calls `restore_under` and `restore_announced_under` with the admission's run (the
/// announcement of a `--wait` run is made under the lease too). Red on the old code: with no lease
/// taken by the admission the first assertion on the lease fails.
#[test]
fn c5b_an_offsite_restore_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::new(BUCKET);
    for argv in [
        &["offsite", "restore", "--node", "n1"][..],
        &["offsite", "restore", "--node", "n1", "--wait"][..],
    ] {
        let ran = w.run(argv);
        assert_eq!(ran.code, 1, "{argv:?}: {}", ran.said());
        assert!(
            ran.did_work("from nodes"),
            "{argv:?}: the arm never read the node: {}",
            ran.said()
        );
        assert!(
            ran.worked_under("restore:server:n1"),
            "{argv:?}: the arm read the database without its lease: {}",
            ran.said()
        );
        assert!(
            w.leases().is_empty(),
            "{argv:?}: the failed run kept its lease: {}",
            ran.said()
        );
        w.assert_refused(argv, "restore:server:n1", &["from nodes"]);
        w.release("restore:server:n1");
    }
}

// ---- backup restore ------------------------------------------------------------------------------

/// A backup with one row, signed by this world's computer and encrypted to its secrets store (made
/// by `secrets init --local`): what a restore opens.
fn export_in(w: &World) -> String {
    use azlin_proto::backup::{Export, TableDump, FORMAT};
    use azlin_proto::hrana::Value;
    let init = w.run(&["secrets", "init", "--local"]);
    assert_eq!(init.code, 0, "{}", init.said());
    let cols = [
        "at",
        "bucket",
        "ok",
        "written",
        "verified",
        "lost",
        "wrong",
        "unreadable",
    ]
    .map(String::from)
    .to_vec();
    let mut row = vec![
        Value::Integer(1),
        Value::Text("azlin-canary-a".into()),
        Value::Integer(1),
    ];
    row.extend([5, 5, 0, 0, 0].map(Value::Integer));
    let meta = {
        use super::schema::{EPOCH, VERSION};
        let cols = ["id", "epoch", "version", "applied_at"].map(String::from);
        let row = [1, EPOCH, VERSION, 1_760_000_000].map(Value::Integer);
        TableDump::new("schema_meta", cols.to_vec(), &[row.to_vec()])
    };
    let export = Export {
        format: FORMAT.into(),
        env: "trial".into(),
        made_at: 1_760_000_000,
        tables: vec![TableDump::new("canary_runs", cols, &[row]), meta],
    };
    let packed = super::backup::encode(&export).unwrap();
    let repo = w.dir.path().join("config").join("secrets");
    let sealed = {
        let (io, _out, _err) = w.io();
        let (_run, _entered) = crate::ctx::begin(io);
        let signed = super::backup::signed("trial", &packed).expect("signed by this computer");
        super::secrets::encrypt(&repo, &signed).expect("encrypted to the store")
    };
    let file = w.dir.path().join("export.azlb");
    std::fs::write(&file, sealed).unwrap();
    file.to_str().unwrap().to_string()
}

/// How many rows the restored table holds.
fn restored_rows(w: &World) -> i64 {
    w.rt.block_on(async {
        w.ctl()
            .client
            .query("select count(*) as n from canary_runs", vec![])
            .await
            .unwrap()
            .first()
            .map(|r| r.i64("n"))
            .unwrap()
    })
}

/// `backup restore --from <export> --into-env trial` through `crate::run`, into a database that has
/// its schema: the lease `restore:database` stands while the restore writes its tables, it is given
/// back after, and a second run while another holds it is refused naming the holder and the end,
/// before the arm read the export. Two restores over one `--force` would interleave their pages. The
/// hand `Operation::begin` of `backup::restore_recorded` is gone from the arm's path: the arm calls
/// `restore_recorded_held` with the admission's run (taken in the database `--into-env` names, not
/// the run's own). Red on the old code: with no lease taken by the admission the assertion that the
/// restore wrote under its lease fails.
#[test]
fn c5b_a_restore_works_under_its_lease_and_a_second_run_is_refused() {
    let w = World::new(&[]);
    let file = export_in(&w);
    let argv = ["backup", "restore", "--from", &file, "--into-env", "trial"];
    let ran = w.run(&argv);
    assert_eq!(ran.code, 0, "{}", ran.said());
    assert_eq!(restored_rows(&w), 1, "{}", ran.said());
    assert!(
        ran.did_work("canary_runs"),
        "the restore wrote nothing: {}",
        ran.said()
    );
    assert!(
        ran.worked_under("restore:database"),
        "the restore wrote without its lease: {}",
        ran.said()
    );
    assert!(
        w.leases().is_empty(),
        "the lease is given back: {}",
        ran.said()
    );
    w.assert_refused(&argv, "restore:database", &["canary_runs"]);
}

/// A restore into a NEW database - no tables, so no `leases` table to hold a lease in - takes none
/// and works: the one row whose lease the database may not be able to hold
/// (`LeaseMode::AdmissionIfSetUp`; nothing else runs against a database with no tables). A restore
/// that asked the database for a lease first would fail on it for good, and the disaster restore is
/// the command that runs against exactly such a database.
#[test]
fn c5b_a_restore_into_a_new_database_holds_no_lease_and_works() {
    let w = World::bare();
    let file = export_in(&w);
    let ran = w.run(&["backup", "restore", "--from", &file, "--into-env", "trial"]);
    assert_eq!(ran.code, 0, "{}", ran.said());
    assert_eq!(restored_rows(&w), 1, "{}", ran.said());
    assert!(
        !ran.did_work("insert into leases"),
        "a lease was written into a database that has no leases table: {}",
        ran.said()
    );
}

/// AzCtl's restore (`golive_backup_restore`, the typed twin of the row) takes the same lease by the
/// typed call's admission: the restore writes under it, it is given back, and a second restore while
/// another holds it is refused naming the holder and the end. Its plan holds none.
#[test]
fn c5b_the_typed_restore_takes_the_rows_lease_by_the_calls_admission() {
    use super::api::{golive_backup_restore, kinds, OldMaster};
    let w = World::new(&[]);
    let file = std::path::PathBuf::from(export_in(&w));
    let typed = |dry_run: bool| {
        let (io, _out, _err) = w.io();
        w.seen.lock().unwrap().clear();
        let answer = golive_backup_restore(
            io,
            Some("trial"),
            Some(&file),
            None,
            None,
            OldMaster::Needed,
            dry_run,
        );
        let glimpses = std::mem::take(&mut *w.seen.lock().unwrap());
        (answer, glimpses)
    };
    let (plan, glimpses) = typed(true);
    plan.expect("the plan");
    assert!(
        !glimpses
            .iter()
            .any(|g| g.leases.iter().any(|l| l == "restore:database")),
        "a plan held the lease"
    );
    // a restore while another holds the lease is refused, before it wrote anything
    w.hold("restore:database", "ctl:rival:l_1");
    let until = w.until("restore:database");
    let (refused, glimpses) = typed(false);
    let f = refused.expect_err("the lease is held by another run");
    assert_eq!(f.kind, kinds::REFUSED, "{f:?}");
    let want = format!(
        "restore:database is held by another run (ctl:rival:l_1) until {}",
        azlin_proto::time::rfc3339(until)
    );
    assert!(f.message.contains(&want), "{f:?}");
    assert!(
        !glimpses.iter().any(|g| g.sql.contains("canary_runs")),
        "the restore wrote beside a lease it did not hold"
    );
    w.release("restore:database");
    let (done, glimpses) = typed(false);
    let done = done.expect("the restore");
    assert!(done.done, "{done:?}");
    assert!(
        glimpses.iter().any(|g| {
            g.sql.contains("canary_runs") && g.leases.iter().any(|l| l == "restore:database")
        }),
        "the restore wrote without its lease"
    );
    assert!(w.leases().is_empty(), "the lease is given back");
}

// ---- the whole table -----------------------------------------------------------------------------

/// The rows whose lease the arm takes after it confirmed ([`LeaseMode::TakesOverAfterConfirm`]): the
/// admission takes none for them - a take-over stops the run it takes the lease from, so it follows
/// the arm's question - and the arm takes it through its row (`admit_inside`).
pub(super) const TAKEN_OVER: &[&str] = &["rollback"];

/// ARCH29 C5b, the pair test's second half. `operation_tests::every_kind_of_run_is_a_lease_of_the_
/// command_table` compares the NAMES of the table's `lease` column with the kinds of run; that says
/// nothing about whether anything takes the lease a row names (`bucket sweep` named one for a year
/// and its arm took none). Every row that names a lease is listed in [`LEASED`] - with a command line
/// whose admission `c5b_the_admission_of_a_leased_row_holds_its_lease_before_any_arm_runs` sees hold
/// the lease, on the target the row is keyed by - or is one of the [`TAKEN_OVER`] rows, and no other
/// row is. A row with `.lease(kind)` whose arm would be reached with `Admitted::op() == None` is a
/// bug: `lease_target` refuses a leased row no rule keys, and this list fails for it.
#[test]
fn every_leased_row_is_admitted_with_its_lease() {
    let leased: BTreeSet<&str> = COMMANDS
        .iter()
        .chain(TYPED)
        .filter(|c| c.lease.is_some())
        .map(|c| c.path)
        .collect();
    let listed: BTreeSet<&str> = LEASED
        .iter()
        .map(|l| l.row)
        .chain(TAKEN_OVER.iter().copied())
        .collect();
    assert_eq!(
        listed, leased,
        "a row that names a lease is neither admitted with it nor a take-over row (or the other way round)"
    );
    assert_eq!(
        LEASED.len() + TAKEN_OVER.len(),
        leased.len(),
        "a row is listed twice"
    );
    for l in LEASED {
        let spec = spec_of(l.row).expect("the row");
        // a lease is a row of the environment's control database: a row that reads or changes only
        // this computer has none to take it in, and works offline
        assert!(
            spec.effect.changes(),
            "{}: a leased row changes the environment",
            l.row
        );
        assert_ne!(
            spec.lease_mode,
            LeaseMode::TakesOverAfterConfirm,
            "{}",
            l.row
        );
        let name = spec.lease.expect("a lease");
        assert!(
            l.lease == name || l.lease.starts_with(&format!("{name}:")),
            "{}: {} is no lease of the row's `{name}`",
            l.row,
            l.lease
        );
    }
    for row in TAKEN_OVER {
        let spec = spec_of(row).expect("the row");
        assert_eq!(spec.lease_mode, LeaseMode::TakesOverAfterConfirm, "{row}");
        assert!(spec.effect.changes(), "{row}");
    }
    // and no other row says it takes over
    for c in COMMANDS.iter().chain(TYPED) {
        assert_eq!(
            c.lease_mode == LeaseMode::TakesOverAfterConfirm,
            TAKEN_OVER.contains(&c.path),
            "{}",
            c.path
        );
    }
    // no row without a lease has a mode
    for c in COMMANDS.iter().chain(TYPED).filter(|c| c.lease.is_none()) {
        assert_eq!(
            c.lease_mode,
            LeaseMode::Admission,
            "{}: a mode without a lease",
            c.path
        );
    }
}

/// A plan changes nothing and holds nothing: the admission of the `--dry-run` of every leased row
/// that has one takes no lease (its effect is a read for the driver, its gate asks nothing), and
/// `site drain` that names neither `--move` nor `--finish` is a plan too, whatever it is called.
#[test]
fn the_plan_of_a_leased_row_is_admitted_with_no_lease() {
    for l in LEASED {
        let spec = spec_of(l.row).expect("the row");
        if spec.doc != DocKind::Action {
            continue;
        }
        let w = World::new(BUCKET_AND_BLOCK);
        let mut argv = l.argv.to_vec();
        argv.push("--dry-run");
        let admission = w.admission(&argv);
        let admitted = admission
            .result
            .as_ref()
            .unwrap_or_else(|e| panic!("{}: {e:#}", l.row));
        assert!(admitted.op().is_none(), "{}: a plan holds a lease", l.row);
        assert!(w.leases().is_empty(), "{}: a plan wrote a lease row", l.row);
        w.end(admission);
    }
    let w = World::new(BUCKET_AND_BLOCK);
    let admission = w.admission(&["site", "drain", "dc-a"]);
    assert!(admission.result.as_ref().expect("admitted").op().is_none());
    assert!(
        w.leases().is_empty(),
        "a drain that only plans wrote a lease row"
    );
    w.end(admission);
}
