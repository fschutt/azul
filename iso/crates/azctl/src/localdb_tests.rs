//! The local stand-in for Turso, driven by the Hrana client the nodes, azctl, the token server
//! and the watcher use (azlin-proto's `hrana::Client`): tables, rows, the transaction batch with
//! its conditions, the tokens it takes and refuses, the control plane's own schema, and the same
//! answers over a real socket.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use azlin_proto::hrana::{Client, HranaError, HttpPost, Stmt, Value};
use ed25519_dalek::Signer;
use serde_json::{json, Value as Json};

use super::*;

/// The client's transport straight into the stand-in's handler: no socket, the same requests.
#[derive(Clone)]
struct Direct(Arc<Standin>);

impl HttpPost for Direct {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        Box::pin(async move {
            let path = url.trim_start_matches("http://db.test");
            let auth = bearer.map(|t| format!("Bearer {t}"));
            let r = self.0.handle("POST", path, auth.as_deref(), &body);
            Ok((r.status, r.body))
        })
    }
}

/// The key a test's tokens are signed with.
fn key() -> ed25519_dalek::SigningKey {
    ed25519_dalek::SigningKey::from_bytes(&[7u8; 32])
}

/// A token as sqld and Turso take it: EdDSA over `header.claims`, base64url without padding.
fn token(with: &ed25519_dalek::SigningKey, claims: &Json) -> String {
    let header = azlin_proto::b64url(br#"{"alg":"EdDSA","typ":"JWT"}"#);
    let body = azlin_proto::b64url(claims.to_string().as_bytes());
    let input = format!("{header}.{body}");
    let sig = with.sign(input.as_bytes());
    format!("{input}.{}", azlin_proto::b64url(&sig.to_bytes()))
}

fn rw() -> String {
    token(
        &key(),
        &json!({"a": "rw", "exp": azinit::util::now() + 3600}),
    )
}

/// A stand-in in memory that wants the test key's tokens.
fn standin() -> Arc<Standin> {
    Arc::new(Standin::open(None, Some(key().verifying_key())).unwrap())
}

fn client(db: &Arc<Standin>, token: Option<String>) -> Client<Direct> {
    Client::new(Direct(db.clone()), "http://db.test", token)
}

/// One raw pipeline through the handler: its status and its answer.
fn pipeline(db: &Standin, token: Option<&str>, requests: Json) -> (u16, Json) {
    let body = json!({"baton": null, "requests": requests}).to_string();
    let auth = token.map(|t| format!("Bearer {t}"));
    let r = db.handle("POST", "/v2/pipeline", auth.as_deref(), body.as_bytes());
    let v = serde_json::from_slice(&r.body).unwrap_or(Json::Null);
    (r.status, v)
}

fn exec(sql: &str) -> Json {
    json!({"type": "execute", "stmt": {"sql": sql, "args": []}})
}

#[tokio::test]
async fn the_hrana_client_creates_a_table_inserts_and_reads_every_kind_of_value_back() {
    let db = standin();
    let c = client(&db, Some(rw()));
    c.execute(
        "create table t (id integer primary key, name text, data blob, score real, gone text)",
        vec![],
    )
    .await
    .unwrap();
    let inserted = c
        .execute_many(&[Stmt::new(
            "insert into t (name, data, score, gone) values (?, ?, ?, ?)",
            vec![
                Value::Text("ä name".into()),
                Value::Blob(vec![0, 1, 2, 250]),
                Value::Float(1.5),
                Value::Null,
            ],
        )])
        .await
        .unwrap();
    assert_eq!(inserted[0].affected_rows, 1);
    assert_eq!(inserted[0].last_insert_rowid, Some(1));
    let rows = c
        .query("select id, name, data, score, gone from t", vec![])
        .await
        .unwrap();
    assert_eq!(rows.cols, ["id", "name", "data", "score", "gone"]);
    assert_eq!(
        rows.rows,
        vec![vec![
            Value::Integer(1),
            Value::Text("ä name".into()),
            Value::Blob(vec![0, 1, 2, 250]),
            Value::Float(1.5),
            Value::Null,
        ]]
    );
    assert_eq!(rows.affected_rows, 0, "a select changes nothing");
    let missing = c.query("select * from nowhere", vec![]).await.unwrap_err();
    assert!(
        matches!(&missing, HranaError::Stmt(m, _) if m.contains("no such table")),
        "the callers look for SQLite's own words: {missing}"
    );
}

#[tokio::test]
async fn a_transaction_batch_commits_every_statement_or_none() {
    let db = standin();
    let c = client(&db, Some(rw()));
    c.execute(
        "create table k (id integer primary key, v text not null unique)",
        vec![],
    )
    .await
    .unwrap();
    let ins = |v: &str| Stmt::new("insert into k (v) values (?)", vec![Value::Text(v.into())]);
    c.transaction(&[ins("a"), ins("b")]).await.unwrap();
    let err = c.transaction(&[ins("c"), ins("a")]).await.unwrap_err();
    assert!(
        matches!(&err, HranaError::Stmt(m, _) if m.contains("UNIQUE")),
        "the second insert breaks the unique rule: {err}"
    );
    let rows = c.query("select v from k order by v", vec![]).await.unwrap();
    let vs: Vec<String> = rows.iter().map(|r| r.str("v")).collect();
    assert_eq!(vs, ["a", "b"], "c went with the rolled-back batch");
}

#[test]
fn a_batchs_conditions_skip_the_steps_whose_condition_is_false() {
    let db = standin();
    let t = rw();
    let step = |cond: Option<Json>, sql: &str| match cond {
        Some(c) => json!({"condition": c, "stmt": {"sql": sql, "args": []}}),
        None => json!({"stmt": {"sql": sql, "args": []}}),
    };
    let steps = json!([
        step(None, "create table c (x integer)"),
        step(None, "insert into nowhere values (1)"),
        step(
            Some(json!({"type": "ok", "step": 0})),
            "insert into c values (2)"
        ),
        step(
            Some(json!({"type": "ok", "step": 1})),
            "insert into c values (3)"
        ),
        step(
            Some(json!({"type": "error", "step": 1})),
            "insert into c values (4)"
        ),
        step(
            Some(json!({"type": "not", "cond": {"type": "ok", "step": 2}})),
            "insert into c values (5)"
        ),
        step(
            Some(
                json!({"type": "and", "conds": [{"type": "ok", "step": 0}, {"type": "ok", "step": 2}]})
            ),
            "insert into c values (6)"
        ),
        step(
            Some(
                json!({"type": "or", "conds": [{"type": "ok", "step": 3}, {"type": "error", "step": 3}]})
            ),
            "insert into c values (7)"
        ),
        step(
            Some(json!({"type": "is_autocommit"})),
            "insert into c values (8)"
        ),
    ]);
    let (status, v) = pipeline(
        &db,
        Some(&t),
        json!([{"type": "batch", "batch": {"steps": steps}}, {"type": "close"}]),
    );
    assert_eq!(status, 200, "{v}");
    let r = &v["results"][0];
    assert_eq!(r["type"], "ok", "{v}");
    assert_eq!(r["response"]["type"], "batch");
    let results = r["response"]["result"]["step_results"].as_array().unwrap();
    let errors = r["response"]["result"]["step_errors"].as_array().unwrap();
    let ran: Vec<bool> = results.iter().map(|x| !x.is_null()).collect();
    let failed: Vec<bool> = errors.iter().map(|x| !x.is_null()).collect();
    // step 3 is skipped (step 1 failed), so neither "ok 3" nor "error 3" holds for step 7
    assert_eq!(
        ran,
        [true, false, true, false, true, false, true, false, true]
    );
    assert_eq!(
        failed,
        [false, true, false, false, false, false, false, false, false]
    );
    assert_eq!(v["results"][1]["response"]["type"], "close");
    let (_, rows) = pipeline(&db, Some(&t), json!([exec("select x from c order by x")]));
    let xs: Vec<String> = rows["results"][0]["response"]["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[0]["value"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(xs, ["2", "4", "6", "8"]);
}

/// sqld with `--auth-jwt-key-file` lets in only tokens of its key that have not expired, and a
/// read-only token reads; its health check needs no token.
#[test]
fn a_request_without_a_valid_token_is_refused_as_sqld_refuses_it() {
    let db = standin();
    let select = json!([exec("select 1")]);
    assert_eq!(pipeline(&db, None, select.clone()).0, 401, "no token");
    let other = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
    let forged = token(&other, &json!({"a": "rw"}));
    assert_eq!(
        pipeline(&db, Some(&forged), select.clone()).0,
        401,
        "another key's token"
    );
    let old = token(
        &key(),
        &json!({"a": "rw", "exp": azinit::util::now() - 3600}),
    );
    assert_eq!(
        pipeline(&db, Some(&old), select.clone()).0,
        401,
        "an expired token"
    );
    assert_eq!(pipeline(&db, Some("not.a.token"), select.clone()).0, 401);
    let forever = token(&key(), &json!({"a": "rw"}));
    assert_eq!(
        pipeline(&db, Some(&forever), select.clone()).0,
        200,
        "no expiry: Turso's never"
    );
    assert_eq!(db.handle("GET", "/health", None, b"").status, 200);

    let ro = token(&key(), &json!({"a": "ro", "exp": azinit::util::now() + 60}));
    let (status, v) = pipeline(
        &db,
        Some(&ro),
        json!([exec("select 1 as one"), exec("create table w (x integer)")]),
    );
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v["results"][0]["type"], "ok",
        "a read-only token reads: {v}"
    );
    assert_eq!(v["results"][1]["type"], "error", "and does not write: {v}");
}

#[test]
fn a_stand_in_without_a_key_takes_every_request_as_sqld_without_one_does() {
    let db = Standin::open(None, None).unwrap();
    let (status, v) = pipeline(&db, None, json!([exec("select 1")]));
    assert_eq!(status, 200, "{v}");
}

/// The control plane's schema, its triggers, partial indexes, checks and JSON functions
/// included, applies on the stand-in as on Turso, twice (the second apply adds nothing).
#[tokio::test]
async fn the_control_planes_schema_applies_on_the_stand_in() {
    let db = standin();
    let c = client(&db, Some(rw()));
    let control = include_str!("../../../schema/control.sql");
    let tax = include_str!("../../../schema/tax.sql");
    let n = c.apply_schema(control).await.unwrap();
    assert!(n > 20, "{n} statements");
    c.apply_schema(tax).await.unwrap();
    assert_eq!(
        c.apply_schema(control).await.unwrap(),
        n,
        "again: nothing breaks"
    );
    let info = c.query("pragma table_info(drives)", vec![]).await.unwrap();
    assert!(!info.is_empty(), "the tables are there");
}

#[test]
fn a_pipeline_that_leaves_a_transaction_open_has_it_rolled_back() {
    let db = standin();
    let t = rw();
    pipeline(
        &db,
        Some(&t),
        json!([exec("create table o (x integer)"), {"type": "close"}]),
    );
    let (status, v) = pipeline(
        &db,
        Some(&t),
        json!([exec("begin"), exec("insert into o values (1)")]),
    );
    assert_eq!(status, 200, "{v}");
    let (_, v) = pipeline(
        &db,
        Some(&t),
        json!([exec("select count(*) as n from o"), {"type": "get_autocommit"}]),
    );
    assert_eq!(
        v["results"][0]["response"]["result"]["rows"][0][0]["value"], "0",
        "{v}"
    );
    assert_eq!(v["results"][1]["response"]["is_autocommit"], true, "{v}");
}

#[test]
fn named_arguments_bind_with_their_prefix_or_without() {
    let db = standin();
    let t = rw();
    let (_, v) = pipeline(
        &db,
        Some(&t),
        json!([{"type": "execute", "stmt": {
            "sql": "select :a + @b as s",
            "named_args": [
                {"name": ":a", "value": {"type": "integer", "value": "40"}},
                {"name": "b", "value": {"type": "integer", "value": "2"}}
            ]
        }}]),
    );
    assert_eq!(
        v["results"][0]["response"]["result"]["rows"][0][0]["value"], "42",
        "{v}"
    );
}

#[test]
fn a_request_the_stand_in_does_not_speak_is_an_error_and_v3_is_not_found() {
    let db = standin();
    let t = rw();
    let (status, v) = pipeline(
        &db,
        Some(&t),
        json!([{"type": "describe", "sql": "select 1"}, exec("select 1")]),
    );
    assert_eq!(status, 200);
    assert_eq!(v["results"][0]["type"], "error", "{v}");
    assert!(
        v["results"][0]["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("not supported"),
        "{v}"
    );
    assert_eq!(v["results"][1]["type"], "ok", "the next request still runs");
    let (_, seq) = pipeline(
        &db,
        Some(&t),
        json!([{"type": "sequence", "sql": "create table s (x integer); insert into s values (1);"}]),
    );
    assert_eq!(seq["results"][0]["response"]["type"], "sequence", "{seq}");
    let auth = format!("Bearer {t}");
    let v3 = db.handle("POST", "/v3/pipeline", Some(&auth), b"{}");
    assert_eq!(v3.status, 404, "a v3 client falls back to v2");
    assert_eq!(db.handle("GET", "/v2", None, b"").status, 200);
}

#[test]
fn a_disk_database_keeps_its_rows_across_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let t = rw();
    {
        let db = Standin::open(Some(dir.path()), Some(key().verifying_key())).unwrap();
        pipeline(
            &db,
            Some(&t),
            json!([
                exec("create table d (x integer)"),
                exec("insert into d values (5)")
            ]),
        );
    }
    let db = Standin::open(Some(dir.path()), Some(key().verifying_key())).unwrap();
    let (_, v) = pipeline(&db, Some(&t), json!([exec("select x from d")]));
    assert_eq!(
        v["results"][0]["response"]["result"]["rows"][0][0]["value"], "5",
        "{v}"
    );
    assert!(dir.path().join(DATA_FILE).is_file());
}

#[test]
fn the_public_key_file_sqld_reads_is_the_key_the_stand_in_checks_with() {
    let pem = azlin_proto::keys::ed::spki_pem(&key().verifying_key());
    assert_eq!(public_key_of_pem(&pem).unwrap(), key().verifying_key());
    assert!(
        public_key_of_pem("-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----\n").is_err()
    );
}

/// A transport over a real socket: what the nodes and azctl use.
#[derive(Clone)]
struct OverHttp(reqwest::Client);

impl HttpPost for OverHttp {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> Pin<Box<dyn Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>> {
        Box::pin(async move {
            let mut req = self
                .0
                .post(url)
                .header("content-type", "application/json")
                .body(body);
            if let Some(t) = bearer {
                req = req.bearer_auth(t);
            }
            let r = req.send().await.map_err(|e| e.to_string())?;
            let status = r.status().as_u16();
            let bytes = r.bytes().await.map_err(|e| e.to_string())?;
            Ok((status, bytes.to_vec()))
        })
    }
}

#[tokio::test]
async fn the_stand_in_answers_the_same_over_its_own_port() {
    // reqwest's rustls needs a crypto provider, which another test may have installed or not
    azinit::util::install_crypto_provider();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let db = standin();
    tokio::spawn(serve(listener, db.clone()));
    let base = format!("http://{addr}");
    let health = reqwest::get(format!("{base}/health")).await.unwrap();
    assert_eq!(health.status().as_u16(), 200);
    let c = Client::new(
        OverHttp(reqwest::Client::new()),
        &format!("libsql://{addr}?tls=0"),
        Some(rw()),
    );
    c.execute("create table h (x integer)", vec![])
        .await
        .unwrap();
    c.execute("insert into h values (?)", vec![Value::Integer(3)])
        .await
        .unwrap();
    let rows = c.query("select x from h", vec![]).await.unwrap();
    assert_eq!(rows.rows, vec![vec![Value::Integer(3)]]);
    let anonymous = Client::new(OverHttp(reqwest::Client::new()), &base, None);
    let refused = anonymous.query("select 1", vec![]).await.unwrap_err();
    assert!(matches!(refused, HranaError::Http(401, _)), "{refused}");
}
