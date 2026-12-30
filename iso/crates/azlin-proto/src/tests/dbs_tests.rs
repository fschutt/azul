//! The handle of one database and its guard (ARCH29 9.12.3, 9.12.5 "the guard and its scanner", 4PD-13; planning/architecture.md 4.1): a statement that names a
//! table of another database is refused BEFORE a request is made, a transaction with one foreign statement is refused whole, the tables of every
//! database are any handle's, and in the counting mode the statement goes through and is counted.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::*;
use crate::hrana::{Check, Rows, Stmt, Tx, TxError};

/// A transport that answers every request with the same status and body, and counts the requests: what "the stand-in saw NO request" is.
#[derive(Clone)]
struct Counting {
    requests: Arc<AtomicUsize>,
    status: u16,
    body: &'static str,
}

const ONE_RESULT: &str = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{"cols":[],"rows":[]}}},{"type":"ok","response":{"type":"close"}}]}"#;

impl Counting {
    fn answering(status: u16, body: &'static str) -> Counting {
        Counting {
            requests: Arc::new(AtomicUsize::new(0)),
            status,
            body,
        }
    }

    fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }
}

#[cfg(not(target_family = "wasm"))]
impl HttpPost for Counting {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        _body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        let (status, body) = (self.status, self.body.as_bytes().to_vec());
        Box::pin(async move { Ok((status, body)) })
    }
}

fn handle(db: Db, mode: Mode) -> (Handle<Counting>, Counting) {
    let http = Counting::answering(200, ONE_RESULT);
    let client = Client::new(http.clone(), "http://db.test", None);
    (Handle::new(db, client, mode), http)
}

fn wrong(e: &HranaError) -> (&str, &str, &str) {
    match e {
        HranaError::WrongDatabase {
            table,
            home,
            handle,
        } => (table.as_str(), home, handle),
        other => panic!("not a wrong-database refusal: {other:?}"),
    }
}

/// A read of a table of another database through a handle in the refusing mode is `WrongDatabase`, names the table and both databases, and no request is
/// made; a table of its own database goes through.
#[test]
fn arch31_4p_a_statement_of_another_database_is_refused_before_it_is_sent() {
    let (accounts, http) = handle(Db::Accounts, Mode::Refuse);
    let e = crate::hrana::ready(accounts.query("select * from checkouts where id = ?", vec![]))
        .expect_err("a table of biz through the accounts handle");
    assert_eq!(wrong(&e), ("checkouts", "biz", "accounts"));
    assert_eq!(http.requests(), 0, "the stand-in saw no request");
    crate::hrana::ready(accounts.query("select * from drives where id = ?", vec![]))
        .expect("its own table");
    assert_eq!(http.requests(), 1);
}

/// Every way a statement reaches the door is read: a write, a batch, a transaction, a commit with its checks, a schema. One foreign statement refuses the
/// whole call and sends nothing.
#[test]
fn arch31_4p_one_foreign_statement_refuses_the_whole_call() {
    let (biz, http) = handle(Db::Biz, Mode::Refuse);
    let own = Stmt::new("insert into checkouts(id) values(?)", vec![]);
    let foreign = Stmt::new("update drives set status = 'x' where id = ?", vec![]);
    let batch = [own.clone(), foreign.clone()];
    let e = crate::hrana::ready(biz.execute_many(&batch)).expect_err("a batch");
    assert_eq!(wrong(&e).0, "drives");
    let e = crate::hrana::ready(biz.transaction(&batch)).expect_err("a transaction");
    assert_eq!(wrong(&e).0, "drives");
    let e = crate::hrana::ready(biz.execute("delete from drives", vec![])).expect_err("an execute");
    assert_eq!(wrong(&e).0, "drives");
    let mut tx = Tx::new();
    tx.push(own.clone());
    tx.check(
        Check::Exists("select 1 from drive_claims where drive = ?".into(), vec![]),
        "a check over a table of another database",
    );
    let TxError::Failed(e) = crate::hrana::ready(biz.commit(&tx)).expect_err("a commit") else {
        panic!("a refusal is a failure, not a refused check");
    };
    assert_eq!(wrong(&e).0, "drive_claims");
    let e = crate::hrana::ready(biz.apply_schema(
        "create table if not exists checkouts (id text primary key); create table if not exists drives (id text primary key);",
    ))
    .expect_err("a schema that makes a table of another database");
    assert_eq!(wrong(&e).0, "drives");
    assert_eq!(http.requests(), 0, "not one request left");
}

/// A helper that takes a plain `&Client`, as the helpers of `rowsig` and the modules of the token server do.
async fn read_through<H: HttpPost>(db: &Client<H>, sql: &str) -> Result<Rows, HranaError> {
    db.query(sql, vec![]).await
}

/// The guard travels with the client: a handle passed to a function that asks for a `&Client` is refused and counted exactly as through its own methods,
/// and a clone of that client shares the counts (ARCH29 9.12.3: the guard runs on every statement of the whole suite, helpers included).
#[test]
fn arch31_4p_the_guard_travels_with_the_client_into_a_helper() {
    let (accounts, http) = handle(Db::Accounts, Mode::Refuse);
    let e = crate::hrana::ready(read_through(&accounts, "select * from checkouts"))
        .expect_err("a table of biz through a helper");
    assert_eq!(wrong(&e), ("checkouts", "biz", "accounts"));
    assert_eq!(http.requests(), 0, "refused before it was sent");
    crate::hrana::ready(read_through(&accounts, "select * from drives")).expect("its own table");
    let seen = accounts.counts();
    assert_eq!((seen.seen, seen.foreign), (2, 1));
    let clone: Client<Counting> = accounts.client().clone();
    crate::hrana::ready(read_through(&clone, "select * from checkouts"))
        .expect_err("a clone of the guarded client is guarded too");
    assert_eq!(accounts.counts().foreign, 2, "the clones share the counts");
    assert_eq!(
        accounts.counts().tables,
        vec![("checkouts".to_string(), Db::Biz, 2)],
        "and the distinct foreign tables are kept with their count, beyond the first few statements"
    );
}

/// A client that was never made a handle is unguarded (a node's, a probe's), and `Handle::new` leaves the client it was given as it was.
#[test]
fn arch31_4p_a_client_that_is_not_a_handle_stays_unguarded() {
    let http = Counting::answering(200, ONE_RESULT);
    let plain = Client::new(http.clone(), "http://db.test", None);
    let made = Handle::new(Db::Accounts, plain.clone(), Mode::Refuse);
    crate::hrana::ready(plain.query("select * from checkouts", vec![]))
        .expect("the plain client is not guarded");
    assert_eq!(http.requests(), 1);
    assert_eq!(made.counts().seen, 0, "and the handle saw none of it");
}

/// A transport that is not `Clone` serves every handle of one physical database (the token server's tests use such transports): the clients share it.
struct Bare {
    requests: Arc<AtomicUsize>,
}

#[cfg(not(target_family = "wasm"))]
impl HttpPost for Bare {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        _body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { Ok((200, ONE_RESULT.as_bytes().to_vec())) })
    }
}

#[test]
fn arch31_4p_one_transport_serves_every_handle_without_being_cloned() {
    let requests = Arc::new(AtomicUsize::new(0));
    let client = Client::new(
        Bare {
            requests: Arc::clone(&requests),
        },
        "http://db.test",
        None,
    );
    let all = Dbs::one_physical(&client, Mode::Count);
    for (db, sql) in [
        (Db::Ctl, "select * from nodes"),
        (Db::Accounts, "select * from drives"),
        (Db::Biz, "select * from checkouts"),
    ] {
        let h = all.get(db).expect("the physical database has all eight");
        crate::hrana::ready(h.query(sql, vec![])).expect("its own table");
        assert_eq!(h.counts().foreign, 0);
    }
    assert_eq!(
        requests.load(Ordering::SeqCst),
        3,
        "one transport, three requests"
    );
    let again = all.clone();
    assert_eq!(again.held().len(), 8);
}

/// A sub-select is read like the statement it is, a table of every database is any handle's, and a name the matrix does not list (a node's own SQLite
/// table) is neutral.
#[test]
fn arch31_4p_the_guard_reads_sub_selects_and_lets_the_shared_and_unknown_tables_through() {
    let (ctl, http) = handle(Db::Ctl, Mode::Refuse);
    let e = crate::hrana::ready(ctl.query(
        "select * from blocks where id in (select block_id from drives)",
        vec![],
    ))
    .expect_err("a sub-select over accounts");
    assert_eq!(wrong(&e), ("drives", "accounts", "ctl"));
    for sql in [
        "select holder from leases where name = ?",
        "select version from schema_meta where id = 1",
        "select chunk_id from missing where slot = ?1",
        "select * from nodes n join blocks b on b.id = n.block_id",
        "select * from restore_requests where id = ?",
    ] {
        crate::hrana::ready(ctl.query(sql, vec![])).unwrap_or_else(|e| panic!("{sql}: {e:?}"));
    }
    assert_eq!(http.requests(), 5);
    // `fleet` lies beside `ctl` until somebody moves it, so a handle for that address takes the tables of both
    let (fleet, _) = handle(Db::Fleet, Mode::Refuse);
    assert!(foreign_table(fleet.db(), "select * from restore_requests").is_none());
    assert_eq!(
        foreign_table(fleet.db(), "select * from drives").map(|(t, _)| t),
        Some("drives".to_string())
    );
}

/// The counting mode of the logical split: the statement goes through, and is counted with the first few, so a test can say "the token server's foreign
/// statements are these".
#[test]
fn arch31_4p_in_the_counting_mode_a_foreign_statement_is_sent_and_counted() {
    let (ops, http) = handle(Db::Ops, Mode::Count);
    crate::hrana::ready(ops.query("select * from sites", vec![])).expect("its own");
    crate::hrana::ready(ops.query("select * from drives join checkouts on 1", vec![]))
        .expect("counted, not refused");
    let clone = ops.clone();
    crate::hrana::ready(clone.query("select * from blocks", vec![])).expect("through a clone");
    assert_eq!(http.requests(), 3);
    let counts = ops.counts();
    assert_eq!(
        (counts.seen, counts.foreign),
        (3, 2),
        "clones share the counter"
    );
    assert_eq!(
        counts.first[0],
        (
            "drives".to_string(),
            Db::Accounts,
            "select * from drives join checkouts on 1".to_string()
        )
    );
    assert_eq!(counts.first[1].0, "blocks");
}

/// A database with an address of its own takes its own tables and those that every database has. A statement for the database that it lay
/// beside is refused before it is sent, so a program that still means the old address is told and does not write into the wrong one.
#[test]
fn a_database_with_its_own_address_takes_no_table_of_ctl() {
    let http = Counting::answering(200, ONE_RESULT);
    let client = Client::new(http.clone(), "http://db.test", None);
    for (db, own, others) in [
        (
            Db::Tele,
            "node_status",
            ["nodes", "bucket_frozen", "node_logs", "images"],
        ),
        (
            Db::Fleet,
            "disk_states",
            ["nodes", "node_status", "node_logs", "images"],
        ),
        (
            Db::Bulk,
            "node_logs",
            ["nodes", "node_status", "disk_states", "images"],
        ),
        (
            Db::Rel,
            "images",
            ["nodes", "node_status", "disk_states", "node_logs"],
        ),
        (
            Db::Ctl,
            "nodes",
            ["node_status", "disk_states", "node_logs", "images"],
        ),
    ] {
        let handle = Handle::apart(db, client.clone());
        for table in [own, "leases", "schema_meta"] {
            crate::hrana::ready(handle.query(&format!("select * from {table}"), vec![]))
                .unwrap_or_else(|e| panic!("{table} at {}: {e:?}", db.name()));
        }
        let before = http.requests();
        for table in others {
            let e = crate::hrana::ready(handle.query(&format!("select * from {table}"), vec![]))
                .expect_err("a table of another database");
            assert_eq!(wrong(&e).2, db.name(), "{table}");
        }
        assert_eq!(http.requests(), before, "none of them was sent");
    }
}

/// A program asks for the database it means. Before the move the handle of `ctl` answers for the four beside it, afterwards their own; for the
/// operator's three there is never another one.
#[test]
fn a_program_finds_a_database_before_and_after_it_was_moved() {
    let http = Counting::answering(200, ONE_RESULT);
    let client = Client::new(http, "http://db.test", None);
    let before = Dbs::new().with(Handle::new(Db::Ctl, client.clone(), Mode::Refuse));
    for db in [Db::Ctl, Db::Rel, Db::Fleet, Db::Tele, Db::Bulk] {
        let found = before.at(db).expect("it lies at the address of ctl");
        assert_eq!(found.db(), Db::Ctl);
        let table = crate::schema::tables_in(crate::schema::own_sql(db));
        let table = table.first().expect("a file has tables");
        crate::hrana::ready(found.query(&format!("select * from {table}"), vec![]))
            .unwrap_or_else(|e| panic!("{table}: {e:?}"));
    }
    for db in [Db::Ops, Db::Accounts, Db::Biz] {
        assert!(before.at(db).is_none(), "{}", db.name());
    }
    let after = before.with(Handle::apart(Db::Tele, client));
    assert_eq!(after.at(Db::Tele).map(Handle::db), Some(Db::Tele));
    assert_eq!(after.at(Db::Fleet).map(Handle::db), Some(Db::Ctl));
}

/// The handles a process holds: all eight over one physical database for the dev stack, a subset for a process that may not open the others.
#[test]
fn arch31_4p_a_process_holds_the_handles_it_may_open() {
    let http = Counting::answering(200, ONE_RESULT);
    let client = Client::new(http, "http://db.test", None);
    let all = Dbs::one_physical(&client, Mode::Count);
    assert_eq!(all.held(), Db::ALL);
    assert_eq!(all.get(Db::Biz).map(Handle::db), Some(Db::Biz));
    let token_server = Dbs::new()
        .with(Handle::new(Db::Ctl, client.clone(), Mode::Refuse))
        .with(Handle::new(Db::Accounts, client.clone(), Mode::Refuse))
        .with(Handle::new(Db::Biz, client.clone(), Mode::Refuse));
    assert!(
        token_server.get(Db::Ops).is_none(),
        "the token server holds no handle for ops"
    );
    let again = token_server
        .clone()
        .with(Handle::new(Db::Ctl, client, Mode::Count));
    assert_eq!(
        again.get(Db::Ctl).map(Handle::mode),
        Some(Mode::Count),
        "a second handle replaces the first"
    );
    assert_eq!(again.held().len(), 3);
}

/// The probe sorts the answer: a 200 opens, a 401 or 403 is a refusal, and anything else is "could not tell", never a refusal.
#[test]
fn arch31_4p_a_probe_says_opens_refused_or_unreachable() {
    let ask = |status: u16, body: &'static str| {
        crate::hrana::ready(probe(
            Counting::answering(status, body),
            "http://db.test",
            "t",
        ))
    };
    assert_eq!(ask(200, ONE_RESULT), Probe::Opens);
    assert!(matches!(ask(401, "unauthorized"), Probe::Refused(m) if m.contains("401")));
    assert!(matches!(ask(403, "forbidden"), Probe::Refused(m) if m.contains("403")));
    assert!(matches!(ask(500, "boom"), Probe::Unreachable(_)));
    assert!(
        matches!(ask(200, "not json"), Probe::Unreachable(_)),
        "an answer that does not read is not a refusal"
    );
}

/// A transport that answers by the pair of the URL and the bearer: what four databases with their own keys are.
#[derive(Clone)]
struct Keyed(Arc<Vec<(&'static str, &'static str, u16)>>);

#[cfg(not(target_family = "wasm"))]
impl HttpPost for Keyed {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        _body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        let status = self
            .0
            .iter()
            .find(|(u, t, _)| url.contains(u) && Some(*t) == bearer)
            .map_or(401, |(_, _, s)| *s);
        let body = if status == 200 {
            ONE_RESULT
        } else {
            "unauthorized"
        };
        Box::pin(async move { Ok((status, body.as_bytes().to_vec())) })
    }
}

fn set(urls: [&str; 4]) -> Vec<Target> {
    [Db::Ctl, Db::Ops, Db::Accounts, Db::Biz]
        .into_iter()
        .zip(urls)
        .map(|(db, url)| Target {
            db,
            url: url.to_string(),
        })
        .collect()
}

fn subject(label: &str, own: Db, token: &str) -> Subject {
    Subject {
        label: label.to_string(),
        own,
        token: Secret::new(token.to_string()),
    }
}

/// Four databases with their own keys: every token opens its own and is refused on the three others (the positive control first), and the verdict is
/// `ALL GOOD`. A token that opens another database is `STOP: <token> opened <database>`; one that does not open its own is not "refused everywhere".
#[test]
fn arch31_4p_the_check_tries_every_token_on_every_database_and_says_one_line() {
    let targets = set(["ctl.db", "ops.db", "accounts.db", "biz.db"]);
    let subjects = [
        subject("azctl ctl", Db::Ctl, "t-ctl"),
        subject("azctl ops", Db::Ops, "t-ops"),
        subject("token server accounts", Db::Accounts, "t-acc"),
        subject("token server biz", Db::Biz, "t-biz"),
    ];
    let good = Keyed(Arc::new(vec![
        ("ctl.db", "t-ctl", 200),
        ("ops.db", "t-ops", 200),
        ("accounts.db", "t-acc", 200),
        ("biz.db", "t-biz", 200),
    ]));
    let v = crate::hrana::ready(check_scope(&good, &targets, &subjects));
    assert_eq!(v.line(), "ALL GOOD");
    assert!(v.good());
    assert_eq!(v.pairs.len(), 16, "four tokens on four databases");
    // each token is tried on its own database first
    for chunk in v.pairs.chunks(4) {
        assert_eq!(chunk[0].expected, Expect::Opens, "{chunk:?}");
        assert!(chunk[1..].iter().all(|p| p.expected == Expect::Refused));
    }
    // the biz token also opens accounts: a leak, and the line names whose
    let leaky = Keyed(Arc::new(vec![
        ("ctl.db", "t-ctl", 200),
        ("ops.db", "t-ops", 200),
        ("accounts.db", "t-acc", 200),
        ("biz.db", "t-biz", 200),
        ("accounts.db", "t-biz", 200),
    ]));
    let v = crate::hrana::ready(check_scope(&leaky, &targets, &subjects));
    assert_eq!(v.line(), "STOP: token server biz opened accounts");
    assert!(!v.good());
    // a mistyped token is refused everywhere, own database included: that is a STOP of its own, not a pass
    let typo = [subject("azctl ops", Db::Ops, "t-oops")];
    let v = crate::hrana::ready(check_scope(&good, &targets, &typo));
    assert!(
        v.line()
            .starts_with("STOP: azctl ops does not open its own database ops"),
        "{}",
        v.line()
    );
}

/// A set whose databases are one (the logical split: every descriptor names one physical database) is not a set a token can be tried across: the line says
/// so and is never `ALL GOOD`.
#[test]
fn arch31_4p_a_set_that_is_not_split_is_never_all_good() {
    let targets = set(["one.db", "one.db", "one.db", "one.db"]);
    let subjects = [subject("azctl ops", Db::Ops, "t")];
    let every = Keyed(Arc::new(vec![("one.db", "t", 200)]));
    let v = crate::hrana::ready(check_scope(&every, &targets, &subjects));
    assert!(v.line().starts_with("NOT SPLIT: "), "{}", v.line());
    assert!(!v.good());
    assert_eq!(shared_urls(&targets).len(), 6, "every pair of four");
    // a set with a pair that shares a URL still checks the rest
    let some = set(["a.db", "b.db", "b.db", "c.db"]);
    assert_eq!(shared_urls(&some), [(Db::Ops, Db::Accounts)]);
}
