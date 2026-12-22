//! ARCH31-4a (X-DELTA-ARCH31-1, ARCH29 9.10.8 (a)): what a REAL sqld does with the tokens azctl
//! mints, run on the sqld the stack and CI use, so that no test has to believe the local stand-in
//! (`azctl local-db`) about it. The review ran sqld 0.24.31; CI downloads 0.24.32
//! (`iso/scripts/tool-pins.toml`, `[download.sqld]`): the two versions this file was written on.
//!
//! The facts, as the Hrana client the nodes use sees them: a token with the whole-database claim
//! `"a": "ro"` is refused every write with HTTP 403; the per-table `fine_grained_permissions` claim
//! that `mint_node_jwt` puts in every node's token is not read at all, so a node token is a
//! whole-database read-write token (DDL included). Five tests:
//!
//! - [`arch31_4a_sqld_refuses_the_read_only_token_every_write_and_ignores_the_per_table_claim`]
//!   documents that, and passes today: nobody is to believe a per-table grant protects a table on
//!   a self-hosted sqld.
//! - [`arch31_4a_the_stand_in_answers_as_sqld_does`] asks the very same questions ([`the_facts`]) of
//!   `azctl local-db` served on a port, and runs everywhere: the stand-in the local stack and most
//!   tests run on answers as the sqld it stands for, not stricter (the stand-in of before refused a
//!   node's write to a table its claim did not name, so no local test could see X-DELTA-ARCH31-1).
//! - [`arch31_4a_sqld_answers_the_file_functions_to_every_token_the_read_only_one_included`] and
//!   [`arch31_4a_sqld_reads_a_missing_a_as_full_access_an_unknown_a_as_401_and_p_as_a_namespace_permission`]
//!   document the rest of what the review of the design found (ARCH31R-1, -1.3): the shell's file
//!   functions answer a READ-ONLY token (it writes and reads the server's files), a token with no `a`
//!   claim is full access, an unknown `a` is a 401, and `p` is a namespace permission.
//! - [`arch31_4a_a_node_token_is_refused_a_write_to_a_table_its_grants_do_not_name`] is the
//!   PROPERTY the split by writer (ARCH31-4d) makes true; it fails today, and is ignored under the
//!   register row X-DELTA-ARCH31-1 until then.
//!
//! The sqld tests start the sqld named by `AZLIN_SQLD` on a loopback port, in a temp folder, with a
//! key made by the test, and kill it when the test ends, however it ends. A sqld that cannot be run (the
//! variable unset, a binary that is not there or not of a version these facts were seen on, a
//! port that is taken, a process that never answers) is [`NotRun`]: the test says why and FAILS,
//! because a skip is no outcome a Rust test has and a test that proved nothing must not be green.
//!
//! Run: `AZLIN_SQLD=<sqld> cargo test -p azctl --features dev --lib -- --ignored arch31_4a_`.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use azinit::util::http::{control_client, ControlClient};
use azlin_proto::authority::{self, Role, Verb};
use azlin_proto::hrana::HranaError;
use azlin_proto::keys::Seed;

use crate::localdb::{self, Standin};

use super::control::{jwt_public_pem, mint_jwt, mint_node_jwt};

/// The schema the nodes and the token server run on: every schema file, in the one sqld database of this fixture.
const CONTROL_SQL: &str = azlin_proto::schema::all();

/// The sqld versions the facts below were seen on: the review's and the one CI downloads.
const OBSERVED_ON: [&str; 2] = ["0.24.31", "0.24.32"];

/// How long a sqld has to answer its first request.
const UP_WITHIN: Duration = Duration::from_secs(30);

/// The prefix of a run's temp folder: a stray process of a killed test is found by it (`pgrep -f`).
const DIR_PREFIX: &str = "azctl-sqld-proof-";

/// The words sqld answers a write of a read-only token with.
const READ_ONLY_WORDS: &str = "Current session doesn't not have Write permission";

/// Why a sqld test did not run: said, and never a pass.
#[derive(Debug, PartialEq, Eq)]
struct NotRun(String);

/// The sqld program `AZLIN_SQLD` names (`var`: its value).
fn sqld_program(var: Option<&str>) -> Result<PathBuf, NotRun> {
    let named = var
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            NotRun(format!(
                "AZLIN_SQLD is not set: it names the sqld program ({})",
                OBSERVED_ON.join(" or ")
            ))
        })?;
    let path = PathBuf::from(named);
    match std::fs::metadata(&path) {
        Ok(m) if m.is_file() => Ok(path),
        Ok(_) => Err(NotRun(format!(
            "AZLIN_SQLD names {named}, which is no file"
        ))),
        Err(e) => Err(NotRun(format!(
            "AZLIN_SQLD names {named}, which cannot be looked at: {e}"
        ))),
    }
}

/// The version in `sqld --version`'s words (`sqld sqld 0.24.31 (e88c6b51 2025-01-06)`), when it is
/// one of [`OBSERVED_ON`]: a newer sqld may enforce what this one does not, and these facts say
/// nothing about it.
fn check_version(words: &str) -> Result<String, NotRun> {
    let version = words
        .split_whitespace()
        .find(|w| {
            let mut parts = w.split('.');
            (0..3).all(|_| {
                parts
                    .next()
                    .is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            }) && parts.next().is_none()
        })
        .map(str::to_string);
    match version {
        Some(v) if OBSERVED_ON.contains(&v.as_str()) => Ok(v),
        Some(v) => Err(NotRun(format!(
            "this sqld is {v}: the facts of this file were seen on {} only, and a newer sqld may enforce what these do not (run them there, then change them)",
            OBSERVED_ON.join(" and ")
        ))),
        None => Err(NotRun(format!(
            "`--version` of this program says {words:?}, which names no sqld version"
        ))),
    }
}

/// Unwraps a sqld that could be run, or fails the test saying why it did not run.
fn must_run<T>(r: Result<T, NotRun>) -> T {
    match r {
        Ok(v) => v,
        Err(NotRun(why)) => panic!("NOT RUN, so not a pass: {why}"),
    }
}

/// Waits until `up` says the server answers, the process `child` exits (a port that is taken, a
/// key that does not read) or `patience` is over. A process that is gone is never taken for one
/// that is slow, and a server that never answered is never taken for up.
async fn wait_up<F, Fut>(
    child: &mut Child,
    log: &Path,
    mut up: F,
    patience: Duration,
) -> Result<(), NotRun>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let tail = || {
        let said = std::fs::read_to_string(log).unwrap_or_default();
        let lines: Vec<&str> = said.lines().rev().take(6).collect();
        lines.into_iter().rev().collect::<Vec<_>>().join(" | ")
    };
    let until = Instant::now() + patience;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(NotRun(format!(
                    "sqld exited at its start ({status}; a port that is taken does this): {}",
                    tail()
                )))
            }
            Ok(None) => {}
            Err(e) => return Err(NotRun(format!("sqld cannot be waited for: {e}"))),
        }
        if up().await {
            return Ok(());
        }
        if Instant::now() >= until {
            return Err(NotRun(format!(
                "sqld did not answer within {} s: {}",
                patience.as_secs(),
                tail()
            )));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A running sqld: a temp folder, a loopback port, the key's public half. Killed when dropped, so
/// a failed assertion leaves no process behind.
struct Sqld {
    child: Child,
    dir: tempfile::TempDir,
    port: u16,
}

impl Drop for Sqld {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Sqld {
    /// Starts `program` with `seed`'s public key and waits until it answers `probe_token`'s query.
    async fn start(program: &Path, seed: &Seed, probe_token: &str) -> Result<Sqld, NotRun> {
        let said = Command::new(program)
            .arg("--version")
            .output()
            .map_err(|e| NotRun(format!("{} does not run: {e}", program.display())))?;
        check_version(&String::from_utf8_lossy(&said.stdout))?;
        let dir = tempfile::Builder::new()
            .prefix(DIR_PREFIX)
            .tempdir()
            .map_err(|e| NotRun(format!("no temp folder: {e}")))?;
        let key = dir.path().join("jwt-key.pem");
        std::fs::write(&key, jwt_public_pem(seed))
            .map_err(|e| NotRun(format!("the key file cannot be written: {e}")))?;
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .map(|a| a.port())
            .map_err(|e| NotRun(format!("no loopback port: {e}")))?;
        let log = dir.path().join("sqld.log");
        let out = std::fs::File::create(&log)
            .map_err(|e| NotRun(format!("the log cannot be made: {e}")))?;
        let err = out
            .try_clone()
            .map_err(|e| NotRun(format!("the log cannot be shared: {e}")))?;
        let mut child = Command::new(program)
            .arg("--db-path")
            .arg(dir.path().join("db"))
            .args(["--http-listen-addr", &format!("127.0.0.1:{port}")])
            .arg("--auth-jwt-key-file")
            .arg(&key)
            .arg("--no-welcome")
            .stdout(Stdio::from(out))
            .stderr(Stdio::from(err))
            .spawn()
            .map_err(|e| NotRun(format!("{} does not start: {e}", program.display())))?;
        let probe = control_client(&url_of(port), Some(probe_token.to_string()));
        let probe = &probe;
        let waited = wait_up(
            &mut child,
            &log,
            move || async move { probe.query("select 1", vec![]).await.is_ok() },
            UP_WITHIN,
        )
        .await;
        if let Err(e) = waited {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(Sqld { child, dir, port })
    }

    /// The server's own folder: its key file, its log and its database live here.
    fn dir(&self) -> &Path {
        self.dir.path()
    }

    /// The Hrana client the nodes use, with `token`.
    fn client(&self, token: &str) -> ControlClient {
        control_client(&url_of(self.port), Some(token.to_string()))
    }
}

fn url_of(port: u16) -> String {
    format!("libsql://127.0.0.1:{port}?tls=0")
}

/// What a real sqld did with one statement, as the Hrana client the nodes use sees it.
#[derive(Debug, PartialEq, Eq)]
enum Said {
    /// The statement ran and changed this many rows.
    Done(u64),
    /// The engine judged the statement and it failed (a constraint, no such table): the token was
    /// allowed to try.
    Failed(String),
    /// The server refused the request itself, with this status and these words (403: the token's
    /// rights; 401: no token that holds).
    Refused(u16, String),
    /// Anything else (a transport that failed, an answer that does not read): no verdict.
    Unclear(String),
}

impl Said {
    /// Refused by the token's rights.
    fn forbidden(&self) -> bool {
        matches!(self, Said::Refused(403, _))
    }
}

async fn say(c: &ControlClient, sql: &str) -> Said {
    match c.execute(sql, vec![]).await {
        Ok(n) => Said::Done(n),
        Err(HranaError::Http(status, words)) => Said::Refused(status, words),
        Err(e @ (HranaError::Stmt(..) | HranaError::Partial { .. })) => Said::Failed(e.to_string()),
        Err(e) => Said::Unclear(e.to_string()),
    }
}

/// A count (or any integer) the operator's token reads: `sql` selects it as `n`.
async fn n(admin: &ControlClient, sql: &str) -> i64 {
    let rows = admin.query(sql, vec![]).await.expect("the operator reads");
    rows.first()
        .expect("a row")
        .int("n")
        .expect("an integer named n")
}

/// The claims of a JWT, unverified.
fn claims_of(jwt: &str) -> serde_json::Value {
    let part = jwt.split('.').nth(1).expect("a JWT");
    serde_json::from_slice(&azlin_proto::b64url_decode(part).expect("base64url")).expect("JSON")
}

/// A token with the claims `claims` as they stand, signed with `seed`'s key (EdDSA) as sqld takes them: the
/// shapes azctl never mints (no `a`, an unknown `a`, a `p` claim) are the ones the facts below are about.
fn raw_jwt(seed: &Seed, claims: &serde_json::Value) -> String {
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::EdDSA),
        claims,
        &jsonwebtoken::EncodingKey::from_ed_der(&azlin_proto::keys::ed::pkcs8_der(
            &seed.identity(),
        )),
    )
    .expect("a signed token")
}

const INSERT_DRIVE: &str = "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at) values('d2', 'd-2', 1, 'personal', 1, 1)";
const UPDATE_DRIVE: &str = "update drives set status = 'closed' where id = 'd1'";
const DELETE_DRIVE: &str = "delete from drives where id = 'd2'";
const UPDATE_BLOCK: &str = "update blocks set k = 3 where id = 1";
const RENUMBER: &str = "update restore_requests set rowid = 999 where id = 'r1'";
const FLIP: &str = "update restore_requests set status = 'done' where id = 'r1'";
const FORGE: &str = "insert or replace into restore_requests(id, bucket, prefix, as_of, requested_at, sig) values('r1', 'd-1', '', 1, 1, 'FORGED')";
const WIPE: &str = "delete from restore_requests";
const MAKE_TABLE: &str = "create table evil (x integer)";
const DROP_TABLE: &str = "drop table evil";

/// The tokens of this file: the four azctl mints (the operator's, a node's, a read-only one and an expired
/// one, by the functions azctl mints them with) and the two shapes it never mints, which sqld answers
/// in ways a mint path that forgets or garbles `a` would meet: no `a` claim at all, and an unknown one.
struct Tokens {
    admin: String,
    node: String,
    ro: String,
    expired: String,
    noa: String,
    bogus: String,
}

fn mint_tokens(seed: &Seed) -> Tokens {
    let now = azinit::util::now();
    Tokens {
        admin: mint_jwt(seed, "rw", now + 3600, Some("ctl")).expect("the operator's token"),
        node: mint_node_jwt(seed, now + 3600, "n1").expect("a node's token"),
        ro: mint_jwt(seed, "ro", now + 3600, Some("ctl-ro")).expect("a read-only token"),
        expired: mint_jwt(seed, "rw", now - 3600, Some("ctl")).expect("an expired token"),
        noa: raw_jwt(seed, &serde_json::json!({ "exp": now + 3600 })),
        bogus: raw_jwt(
            seed,
            &serde_json::json!({ "a": "bogus", "exp": now + 3600 }),
        ),
    }
}

/// A control database on a server that is up, with `control.sql` applied, one block, one drive and one
/// restore request, and a client for each token of [`Tokens`].
struct Proof {
    /// The real sqld, when it is one: killed when dropped. The stand-in is a task of the test's own
    /// runtime and ends with it.
    sqld: Option<Sqld>,
    seed: Seed,
    admin: ControlClient,
    node: ControlClient,
    ro: ControlClient,
    expired: ControlClient,
    noa: ControlClient,
    bogus: ControlClient,
    node_token: String,
}

impl Proof {
    /// The real sqld of a test that asks one.
    fn sqld(&self) -> &Sqld {
        self.sqld.as_ref().expect("a test of the real sqld")
    }
}

/// The fixture on the server at `url`.
async fn provision(sqld: Option<Sqld>, url: &str, seed: Seed, t: Tokens) -> Proof {
    let admin = control_client(url, Some(t.admin));
    admin
        .apply_schema(CONTROL_SQL)
        .await
        .expect("the schema files apply");
    for sql in [
        "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1', 'B', 1)",
        "insert into drives(id, bucket, block_id, tier, quota_bytes, created_at) values('d1', 'd-1', 1, 'personal', 1, 1)",
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values('r1', 'd-1', '', 10, 20, 'queued')",
    ] {
        admin.execute(sql, vec![]).await.expect("the fixture row");
    }
    Proof {
        node: control_client(url, Some(t.node.clone())),
        ro: control_client(url, Some(t.ro)),
        expired: control_client(url, Some(t.expired)),
        noa: control_client(url, Some(t.noa)),
        bogus: control_client(url, Some(t.bogus)),
        admin,
        node_token: t.node,
        seed,
        sqld,
    }
}

/// The fixture on the real sqld `AZLIN_SQLD` names; a sqld that cannot be run fails the test with why.
async fn proof() -> Proof {
    azinit::util::install_crypto_provider();
    let program = must_run(sqld_program(std::env::var("AZLIN_SQLD").ok().as_deref()));
    let seed = Seed::generate();
    let t = mint_tokens(&seed);
    let sqld = must_run(Sqld::start(&program, &seed, &t.admin).await);
    let url = url_of(sqld.port);
    provision(Some(sqld), &url, seed, t).await
}

/// The fixture on `azctl local-db` (the default stand-in: no Turso model) served on a loopback port.
async fn proof_on_the_stand_in() -> Proof {
    azinit::util::install_crypto_provider();
    let seed = Seed::generate();
    let t = mint_tokens(&seed);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let port = listener.local_addr().expect("its address").port();
    let db =
        Arc::new(Standin::open(None, Some(seed.identity().verifying_key())).expect("the stand-in"));
    tokio::spawn(localdb::serve(listener, db));
    provision(None, &url_of(port), seed, t).await
}

/// The statements every kind of write is made of: what a read-only token is refused, and what a
/// node token that is not held to its tables does. Each is judged by what it is, not by the table.
const WRITES: [(&str, &str); 11] = [
    ("insert", INSERT_DRIVE),
    ("update", UPDATE_DRIVE),
    ("update of a rowid", RENUMBER),
    ("delete", WIPE),
    ("replace", "replace into restore_requests(id, bucket, prefix, as_of, requested_at, sig) values('r1', 'd-1', '', 1, 1, 'FORGED')"),
    ("insert or replace", FORGE),
    ("upsert", "insert into restore_requests(id, bucket, prefix, as_of, requested_at) values('r1', 'd-1', '', 1, 1) on conflict(id) do update set status = 'done'"),
    ("insert under with", "with x as (select 'r9' as id) insert into restore_requests(id, bucket, prefix, as_of, requested_at) select id, 'd-1', '', 1, 1 from x"),
    ("create table", MAKE_TABLE),
    ("alter table", "alter table drives add column evil integer"),
    ("pragma that writes", "pragma user_version = 7"),
];

/// X-DELTA-ARCH31-1, characterised (it passes today and says what a self-hosted sqld does, so that
/// nobody believes a per-table grant protects a table there): a token with the whole-database claim
/// `"a": "ro"` is refused every kind of write with HTTP 403 and sqld's own words, and still reads;
/// a node token as `mint_node_jwt` mints it - `"a": "rw"` and `fine_grained_permissions` that name no
/// `drives`, `blocks` only to read and `restore_requests` to write - is refused NOTHING: it inserts,
/// updates, deletes and renumbers where its claim names no right, renumbers a row's `rowid`, forges a
/// signed request and makes and drops a table. An expired token is 401, as the stand-in says.
#[tokio::test]
#[ignore = "needs sqld: AZLIN_SQLD=<path of the sqld binary>"]
async fn arch31_4a_sqld_refuses_the_read_only_token_every_write_and_ignores_the_per_table_claim() {
    the_facts(&proof().await).await;
}

/// The stand-in is no stricter than sqld (ARCH31-4a (b), the pair of the test above, RED on the stand-in
/// of before): the same questions, the same answers - the read-only token is refused every kind of write
/// with HTTP 403 and sqld's words, and a node token is refused nothing, whatever its claim names. The
/// stand-in of before held the node token to its claim with SQLite's authorizer, so this failed at the
/// node's first write to `drives` ("may not data_update on the table drives"). What it does NOT answer
/// as sqld does is the server's host (no file functions: ARCH31R-1) and the namespaces (it has none and
/// reads no `p` claim: finding 11); those facts are sqld's alone.
#[tokio::test]
async fn arch31_4a_the_stand_in_answers_as_sqld_does() {
    the_facts(&proof_on_the_stand_in().await).await;
}

/// What the tokens azctl mints are and are not refused by the server of `p`: the facts of ARCH29
/// 9.10.8 (a), the same for the real sqld and for the stand-in that stands for it.
async fn the_facts(p: &Proof) {
    // the token under test is the node token azctl mints: rw, and a claim that does not name drives
    let claims = claims_of(&p.node_token);
    assert_eq!(claims["a"], "rw", "{claims}");
    let rules = claims["fine_grained_permissions"]
        .as_array()
        .expect("the claim");
    let names = |table: &str| -> Vec<Vec<String>> {
        rules
            .iter()
            .filter(|r| {
                r["t"]
                    .as_array()
                    .is_some_and(|t| t.iter().any(|x| x == table))
            })
            .map(|r| {
                r["a"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect()
    };
    assert!(
        names("drives").is_empty(),
        "the claim names drives: {claims}"
    );
    assert_eq!(
        names("blocks"),
        [["data_read"]],
        "blocks only to read: {claims}"
    );
    assert!(
        names("restore_requests")
            .iter()
            .any(|a| a.iter().any(|x| x == "data_delete")),
        "restore_requests to write: {claims}"
    );

    // the whole-database read-only token: every kind of write is HTTP 403, and nothing happened
    let said = say(&p.ro, "select count(*) as n from drives").await;
    assert_eq!(said, Said::Done(0), "a read-only token reads: {said:?}");
    for (what, sql) in WRITES {
        let said = say(&p.ro, sql).await;
        assert!(
            said.forbidden(),
            "ro, {what}: sqld did not refuse it with 403: {said:?}"
        );
        let Said::Refused(_, words) = &said else {
            unreachable!("forbidden is Refused")
        };
        assert!(
            words.contains(READ_ONLY_WORDS),
            "ro, {what}: sqld's words changed: {words}"
        );
    }
    assert_eq!(n(&p.admin, "select count(*) as n from drives").await, 1);
    assert_eq!(
        n(&p.admin, "select count(*) as n from restore_requests where status = 'queued' and sig is null and rowid = 1").await,
        1,
        "the read-only token changed the request"
    );
    // the node token is a whole-database read-write token: the claim is not read
    assert_eq!(
        say(&p.node, UPDATE_DRIVE).await,
        Said::Done(1),
        "drives: not in the claim"
    );
    assert_eq!(
        n(
            &p.admin,
            "select count(*) as n from drives where status = 'closed'"
        )
        .await,
        1,
        "the node's update of drives landed"
    );
    assert_eq!(say(&p.node, INSERT_DRIVE).await, Said::Done(1));
    assert_eq!(say(&p.node, DELETE_DRIVE).await, Said::Done(1));
    assert_eq!(
        say(&p.node, UPDATE_BLOCK).await,
        Said::Done(1),
        "blocks: the claim names data_read only"
    );
    assert_eq!(
        n(&p.admin, "select k as n from blocks where id = 1").await,
        3,
        "the node's update of a read-only table landed"
    );
    assert_eq!(say(&p.node, FLIP).await, Said::Done(1));
    assert_eq!(say(&p.node, RENUMBER).await, Said::Done(1));
    assert_eq!(
        n(
            &p.admin,
            "select rowid as n from restore_requests where id = 'r1'"
        )
        .await,
        999,
        "the rowid no signature covers was renumbered by a token"
    );
    assert_eq!(say(&p.node, FORGE).await, Said::Done(1));
    assert_eq!(
        n(
            &p.admin,
            "select count(*) as n from restore_requests where sig = 'FORGED'"
        )
        .await,
        1
    );
    assert!(
        matches!(say(&p.node, WIPE).await, Said::Done(c) if c >= 1),
        "the node's delete of every request"
    );
    assert_eq!(
        n(&p.admin, "select count(*) as n from restore_requests").await,
        0
    );
    assert_eq!(say(&p.node, MAKE_TABLE).await, Said::Done(0), "DDL");
    assert_eq!(
        n(
            &p.admin,
            "select count(*) as n from sqlite_master where name = 'evil'"
        )
        .await,
        1,
        "the node's table is there"
    );
    assert_eq!(say(&p.node, DROP_TABLE).await, Said::Done(0));

    // the expired token is a 401, whatever its rights were
    let said = say(&p.expired, "select 1").await;
    assert!(matches!(said, Said::Refused(401, _)), "{said:?}");
    // a token with NO `a` claim is full access (only an absent claim fails open: a mint path that forgets
    // `a` hands out the whole database), and an unknown `a` is a 401 (it fails closed)
    assert_eq!(
        say(&p.noa, UPDATE_DRIVE).await,
        Said::Done(1),
        "a token with neither claim writes"
    );
    let said = say(&p.bogus, "select 1").await;
    assert!(
        matches!(said, Said::Refused(401, _)),
        "an `a` of no known value is no token: {said:?}"
    );
}

/// The PROPERTY of the split by writer (ARCH31-4d; ARCH29 9.10.2 B1.1 (a)): a node token is refused
/// a write to every table its grant set does not name - and to a table it names only to read - by
/// the DATABASE, the one thing a provider's read-only token can be trusted to do. Generated from the
/// matrix ([`authority::TABLES`], the grants `node_permissions` mints): a `delete` of every table
/// the node holds no write verb on, and a DDL statement. RED today: sqld reads no per-table claim,
/// so every cell is let through (the first: the first table of the matrix the node does not write);
/// it turns green when the node's token for `ctl` is minted read-only (4d), and its ignore and its
/// row of `iso/scripts/ignored-tests.tsv` go with the register row.
#[tokio::test]
#[ignore = "red until ARCH31-4d (X-DELTA-ARCH31-1)"]
async fn arch31_4a_a_node_token_is_refused_a_write_to_a_table_its_grants_do_not_name() {
    let p = proof().await;
    let tables: Vec<&str> = authority::TABLES
        .iter()
        .filter(|t| !t.verbs(Role::Node).writes())
        .map(|t| t.name)
        .collect();
    assert!(
        tables.len() > 50 && tables.contains(&"drives") && tables.contains(&"blocks"),
        "the matrix names {} tables the node does not write",
        tables.len()
    );
    assert!(
        authority::table("blocks").is_some_and(|t| t.verbs(Role::Node) == Verb::READ),
        "blocks is a table the node's claim names to read only"
    );
    let mut let_through = Vec::new();
    for table in &tables {
        let said = say(&p.node, &format!("delete from {table}")).await;
        if !said.forbidden() {
            let_through.push(format!("delete from {table}: {said:?}"));
        }
    }
    let said = say(&p.node, MAKE_TABLE).await;
    if !said.forbidden() {
        let_through.push(format!("{MAKE_TABLE}: {said:?}"));
    }
    assert!(
        let_through.is_empty(),
        "a node token (mint_node_jwt) must be refused a write to a table its grants do not name; sqld let {} statements through, the first: {}",
        let_through.len(),
        let_through.first().map_or("", String::as_str)
    );
}

/// ARCH31R-1 (X-DELTA-ARCH31R-1, MAJOR), characterised on the sqld that is run: a token with the claim
/// `"a": "ro"`, a node's token and a token with NO `a` claim are all answered the shell's file functions
/// the binary has built in - `writefile` puts a file on the server's disk (the database's own folder
/// included), `readfile` reads any file, `fsdir` lists a folder, `lsmode` spells a mode. So "refused every
/// write" is true of SQL statements only: a read-only token is no guard of the host, and a self-hosted
/// sqld that holds a node-reachable token is a host that node can write to until a pinned binary answers
/// "no such function" here (the day it does, this test fails and is turned into that fact). Only files of
/// the test's own temp folder are touched.
#[tokio::test]
#[ignore = "needs sqld: AZLIN_SQLD=<path of the sqld binary>"]
async fn arch31_4a_sqld_answers_the_file_functions_to_every_token_the_read_only_one_included() {
    let p = proof().await;
    let now = azinit::util::now();
    let noa = p
        .sqld()
        .client(&raw_jwt(&p.seed, &serde_json::json!({ "exp": now + 3600 })));
    let dir = p.sqld().dir().to_path_buf();
    let key_file = dir.join("jwt-key.pem");
    let key_len =
        i64::try_from(std::fs::metadata(&key_file).expect("the key file").len()).expect("a length");
    for (who, c) in [
        ("a read-only token", &p.ro),
        ("a node token", &p.node),
        ("a token with no `a` claim", &noa),
    ] {
        let target = dir.join(format!("written-by-{}.txt", who.replace([' ', '`'], "-")));
        let wrote = c
            .query(
                "select writefile(?, 'x') as n",
                azlin_proto::args![target.display().to_string()],
            )
            .await
            .unwrap_or_else(|e| panic!("{who}: writefile is refused: {e}"));
        assert_eq!(
            wrote.first().map(|r| r.int("n")),
            Some(Ok(1)),
            "{who}: writefile answers the bytes it wrote"
        );
        assert_eq!(
            std::fs::read_to_string(&target).unwrap_or_default(),
            "x",
            "{who}: the file is on the server's disk"
        );
        let read = c
            .query(
                "select length(readfile(?)) as n",
                azlin_proto::args![key_file.display().to_string()],
            )
            .await
            .unwrap_or_else(|e| panic!("{who}: readfile is refused: {e}"));
        assert_eq!(
            read.first().map(|r| r.int("n")),
            Some(Ok(key_len)),
            "{who}: readfile reads the server's file"
        );
        let listed = c
            .query(
                "select count(*) as n from fsdir(?)",
                azlin_proto::args![dir.display().to_string()],
            )
            .await
            .unwrap_or_else(|e| panic!("{who}: fsdir is refused: {e}"));
        assert!(
            listed
                .first()
                .is_some_and(|r| r.int("n").is_ok_and(|n| n >= 3)),
            "{who}: fsdir lists the server's folder: {listed:?}"
        );
        let mode = c
            .query("select lsmode(?) as m", azlin_proto::args![0o100_644_i64])
            .await
            .unwrap_or_else(|e| panic!("{who}: lsmode is refused: {e}"));
        assert_eq!(
            mode.first().and_then(|r| r.text("m").ok()).as_deref(),
            Some("-rw-r--r--"),
            "{who}: lsmode answers"
        );
    }
}

/// ARCH31R-1.3 / finding 11, characterised on the sqld that is run: a token with NO `a` claim is full
/// access (it writes, DDL included: a mint path that forgets `a` hands out the whole database), an
/// UNKNOWN `a` value is a 401 (only an absent claim fails open), and the `p` claim is a namespace
/// permission: `{"p": {"ro": {"ns": ["default"]}}}` reads and is refused a write with 403,
/// `{"p": {"rw": ..}}` writes, and a token that lists another namespace than the server's one is answered
/// neither (404 or 403). `azctl local-db` has no namespaces and reads no `p`.
#[tokio::test]
#[ignore = "needs sqld: AZLIN_SQLD=<path of the sqld binary>"]
async fn arch31_4a_sqld_reads_a_missing_a_as_full_access_an_unknown_a_as_401_and_p_as_a_namespace_permission(
) {
    let p = proof().await;
    let now = azinit::util::now();
    let client = |claims: serde_json::Value| p.sqld().client(&raw_jwt(&p.seed, &claims));
    let noa = client(serde_json::json!({ "exp": now + 3600 }));
    assert_eq!(
        say(&noa, UPDATE_DRIVE).await,
        Said::Done(1),
        "a token with neither claim writes"
    );
    assert_eq!(
        say(&noa, MAKE_TABLE).await,
        Said::Done(0),
        "and makes tables"
    );
    assert_eq!(say(&noa, DROP_TABLE).await, Said::Done(0));
    for a in [
        "bogus",
        "read-only",
        "readonly",
        "RO",
        "Ro",
        "full",
        "",
        "write",
        "admin",
    ] {
        let c = client(serde_json::json!({ "a": a, "exp": now + 3600 }));
        let said = say(&c, "select 1").await;
        assert!(
            matches!(said, Said::Refused(401, _)),
            "a = {a:?} is no value sqld knows: {said:?}"
        );
    }
    let ro_ns =
        client(serde_json::json!({ "p": { "ro": { "ns": ["default"] } }, "exp": now + 3600 }));
    assert!(
        matches!(say(&ro_ns, "select 1").await, Said::Done(_)),
        "p.ro reads"
    );
    let said = say(&ro_ns, DELETE_DRIVE).await;
    assert!(said.forbidden(), "p.ro is refused a write: {said:?}");
    let rw_ns =
        client(serde_json::json!({ "p": { "rw": { "ns": ["default"] } }, "exp": now + 3600 }));
    assert_eq!(
        say(&rw_ns, UPDATE_BLOCK).await,
        Said::Done(1),
        "p.rw writes"
    );
    let elsewhere =
        client(serde_json::json!({ "p": { "rw": { "ns": ["elsewhere"] } }, "exp": now + 3600 }));
    let said = say(&elsewhere, "select 1").await;
    assert!(
        matches!(said, Said::Refused(403 | 404, _)),
        "a namespace the token does not list is neither read nor written: {said:?}"
    );
}

/// The cells of the harness itself, which run everywhere (no sqld): a sqld that cannot be run is
/// `NotRun` with its reason, and `NotRun` is never a pass (X-DELTA-ARCH31-1's crash cells).
#[test]
fn arch31_4a_a_sqld_that_cannot_be_run_is_not_run_and_says_why() {
    // the variable unset, empty, or naming nothing
    for var in [None, Some(""), Some("  ")] {
        let NotRun(why) = sqld_program(var).unwrap_err();
        assert!(why.contains("AZLIN_SQLD is not set"), "{var:?}: {why}");
    }
    let NotRun(why) = sqld_program(Some("/no/such/folder/sqld")).unwrap_err();
    assert!(why.contains("/no/such/folder/sqld"), "{why}");
    let dir = tempfile::tempdir().unwrap();
    let NotRun(why) = sqld_program(Some(&dir.path().display().to_string())).unwrap_err();
    assert!(why.contains("no file"), "{why}");
    let here = std::env::current_exe().unwrap();
    let named = here.display().to_string();
    assert_eq!(sqld_program(Some(&named)), Ok(here));

    // a version these facts were not seen on, or no version at all
    assert_eq!(
        check_version("sqld sqld 0.24.31 (e88c6b51 2025-01-06)\n"),
        Ok("0.24.31".to_string())
    );
    assert_eq!(check_version("sqld 0.24.32"), Ok("0.24.32".to_string()));
    for words in ["sqld 0.25.0", "sqld 0.24.30", "sqld 1.0.0 (x)", "0.24.310"] {
        let NotRun(why) = check_version(words).unwrap_err();
        assert!(
            why.contains("the facts of this file were seen on"),
            "{words}: {why}"
        );
    }
    for words in ["", "sqld", "sqld v0.24.31", "0.24", "0.24.31.1", "a.b.c"] {
        let NotRun(why) = check_version(words).unwrap_err();
        assert!(why.contains("names no sqld version"), "{words:?}: {why}");
    }
}

/// A process that is gone at its start (a port taken, a key that does not read) is `NotRun` at once
/// with the end of its log; one that never answers is `NotRun` after its patience; neither is taken
/// for a server that is up, and a server that answers is up.
#[tokio::test]
async fn arch31_4a_a_sqld_that_exits_or_never_answers_is_not_run() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("sqld.log");
    std::fs::write(&log, "ERROR sqld: Address already in use\n").unwrap();
    let mut gone = Command::new("sh")
        .args(["-c", "exit 3"])
        .spawn()
        .expect("sh");
    let started = Instant::now();
    let r = wait_up(&mut gone, &log, || async { false }, Duration::from_secs(20)).await;
    let NotRun(why) = r.unwrap_err();
    assert!(
        why.contains("exited at its start") && why.contains("Address already in use"),
        "{why}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "a gone process is told at once, not after the patience"
    );

    let mut silent = Command::new("sh")
        .args(["-c", "exec sleep 30"])
        .spawn()
        .expect("sh");
    let r = wait_up(
        &mut silent,
        &log,
        || async { false },
        Duration::from_millis(300),
    )
    .await;
    let _ = silent.kill();
    let _ = silent.wait();
    let NotRun(why) = r.unwrap_err();
    assert!(why.contains("did not answer"), "{why}");

    let mut alive = Command::new("sh")
        .args(["-c", "exec sleep 30"])
        .spawn()
        .expect("sh");
    let r = wait_up(&mut alive, &log, || async { true }, Duration::from_secs(5)).await;
    let _ = alive.kill();
    let _ = alive.wait();
    assert_eq!(r, Ok(()));
}

/// `NotRun` fails the test that asked for the sqld: it is never a pass.
#[test]
#[should_panic(expected = "NOT RUN, so not a pass: AZLIN_SQLD is not set")]
fn arch31_4a_not_run_is_never_a_pass() {
    let _ = must_run(sqld_program(None));
}

// ---- ARCH31-4R: the statements of the restore latch, on the sqld the stack runs -----------------------------------------------------

/// X-DELTA-OFFSITE6-7 (ARCH31-4R, ARCH29 9.11.5): the statements of the restore latch answer on a REAL sqld as they do on the SQLite stand-in the token server's
/// tests run on, with ids that are no UTF-8. The page statement (a window function, a row-value keyset whose id half is `case ? when 'blob' then ? else
/// cast(? as text) end`, a left join of the latch rows) reads 250 requests, a BLOB id, a text id of bytes that are no UTF-8 and a NULL id over two pages with a
/// cursor typed by the id's kind, each once and none failing the read (the row of a text stamp sorts above every number and is outside the window); the latch's
/// insert (`insert or ignore`) writes a `done` once and a `running` beside it and ignores a second end and a second `running` (the partial unique index and the
/// primary key); a squatter under a status that is none keeps the true end out until the shape delete takes it, and a row the token server wrote has the shape and
/// is never taken by it.
async fn the_latch_statements(p: &Proof) {
    use azlin_proto::restore_latch as rl;
    let sig = "A".repeat(azlin_proto::keys::ed::SIG_B64_LEN);
    let stamp = "cast(strftime('%s', 'now') as integer) - 100";
    for sql in [
        // the leader's bucket: the page attaches the latch rows of the requests of its buckets only
        "insert into buckets(name, block_id, quota_bytes, created_at) values('d-1', 1, 1, 1)".to_string(),
        format!("with recursive c(i) as (select 1 union all select i + 1 from c where i < 250) insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, sig) select 'j_' || printf('%05d', i), 'd-1', '', 1, {stamp}, 'queued', '{sig}' from c"),
        format!("insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values (X'FF00FE', 'd-1', '', 1, {stamp}, 'queued')"),
        format!("insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values (cast(X'C328FF' as text), 'd-1', '', 1, {stamp}, 'queued')"),
        format!("insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values (null, 'd-1', '', 1, {stamp}, 'queued')"),
        "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status) values ('j_text_stamp', 'd-1', '', 1, 'z', 'queued')".to_string(),
    ] {
        p.admin
            .execute(&sql, vec![])
            .await
            .unwrap_or_else(|e| panic!("the fixture row: {sql}: {e}"));
    }
    // the pass: every row of the window once, whatever the id is
    let mut entries: Vec<rl::Entry> = Vec::new();
    let mut after: Option<rl::Position> = None;
    let mut pages = 0;
    loop {
        let stmt = rl::page_stmt(Some(&[1]), after.as_ref(), rl::PageClock::Database);
        let rows = p
            .admin
            .query(&stmt.sql, stmt.args)
            .await
            .unwrap_or_else(|e| panic!("the page {pages} does not read: {e}"));
        let page = rl::read_page(&rows).expect("every row of the page reads");
        pages += 1;
        let (full, last) = (page.full(), page.last().cloned());
        entries.extend(page.entries);
        if !full {
            break;
        }
        after = last;
        assert!(pages < 10, "the pass goes on for ever");
    }
    let kind = |k: &str| entries.iter().filter(|e| e.position.kind == k).count();
    assert_eq!(
        (
            pages,
            entries.len(),
            kind("text"),
            kind("blob"),
            kind("null")
        ),
        (2, 252, 251, 1, 0),
        "two pages: 250 requests, a text id of bytes that are no UTF-8 and a BLOB id; the NULL id sorts last of its stamp and a row value against it is NULL, so no cursor reaches it (a NULL id is no request: nothing is lost)"
    );
    let mut ids: Vec<String> = entries
        .iter()
        .filter_map(|e| e.request.as_ref().map(|r| r.id.clone()))
        .collect();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 250, "each request once");
    assert!(
        entries
            .iter()
            .filter(|e| e.request.is_none())
            .all(|e| e.position.kind != "text" || !e.position.id_prefix.is_ascii()),
        "only a row whose id is no id reads as no request"
    );
    // the latch: an end once, a `running` beside it, a second of either ignored
    let put = |id: &'static str, status: &'static str| {
        p.admin.execute(
            rl::OUTCOME_INSERT_SQL,
            azlin_proto::args![
                id,
                status,
                Some(30i64),
                Some(7i64),
                None::<String>,
                4i64,
                "AAAA",
                100i64,
                Some("sig")
            ],
        )
    };
    assert_eq!(put("j_00001", "done").await.unwrap(), 1);
    assert_eq!(
        put("j_00001", "failed").await.unwrap(),
        0,
        "a second end is ignored by the partial unique index"
    );
    assert_eq!(
        put("j_00001", "running").await.unwrap(),
        1,
        "a running row stands beside an end"
    );
    assert_eq!(
        put("j_00001", "running").await.unwrap(),
        0,
        "and a second one is the primary key's"
    );
    // a squatter under a status that is none keeps the true end out, the shape delete takes it, a row the token server wrote has the shape
    p.admin
        .execute("insert into restore_outcomes(request_id, status, done_at, objects, error, node_id, report_sig, latched_at, sig) values('j_00002', 'cancelled', null, null, null, 4, 'x', 1, 'forged')", vec![])
        .await
        .expect("the squatter");
    assert_eq!(
        put("j_00002", "done").await.unwrap(),
        0,
        "the unique index refuses the true end beside a squatter"
    );
    let sql = rl::outcome_unshaped_delete_sql(true);
    assert_eq!(
        p.admin
            .execute(&sql, azlin_proto::args!["j_00002"])
            .await
            .unwrap(),
        1
    );
    assert_eq!(put("j_00002", "done").await.unwrap(), 1);
    assert_eq!(
        p.admin
            .execute(&sql, azlin_proto::args!["j_00001"])
            .await
            .unwrap(),
        0,
        "a row the token server wrote has the shape and is never taken"
    );
    // the page carries the latch rows of the request it visits, both of j_00001
    let mut with_latch = 0;
    let mut after: Option<rl::Position> = None;
    for _ in 0..2 {
        let stmt = rl::page_stmt(Some(&[1]), after.as_ref(), rl::PageClock::Database);
        let rows = p
            .admin
            .query(&stmt.sql, stmt.args)
            .await
            .expect("the page reads");
        let page = rl::read_page(&rows).expect("the page's rows read");
        with_latch += page
            .entries
            .iter()
            .filter(|e| {
                e.request.as_ref().is_some_and(|r| r.id == "j_00001") && e.outcomes.len() == 2
            })
            .count();
        after = page.last().cloned();
    }
    assert_eq!(
        with_latch, 1,
        "the request with an end and a running row comes with both"
    );
}

/// The latch's statements on the sqld the stack runs (`AZLIN_SQLD`): see [`the_latch_statements`].
#[tokio::test]
#[ignore = "needs sqld: AZLIN_SQLD=<path of the sqld binary>"]
async fn arch31_4r_the_restore_latch_statements_answer_on_a_real_sqld() {
    the_latch_statements(&proof().await).await;
}

/// The same questions of the SQLite stand-in the local stack and the tests run on: it answers as the sqld it stands for.
#[tokio::test]
async fn arch31_4r_the_restore_latch_statements_answer_on_the_stand_in() {
    the_latch_statements(&proof_on_the_stand_in().await).await;
}
