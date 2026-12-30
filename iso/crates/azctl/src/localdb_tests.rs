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

/// The stand-in with Turso's per-table claim enforced: the owner's MODEL of Turso Cloud (C04), which the
/// pinned sqld does not implement (ARCH31-4a). A test that needs it says so by asking for it.
fn model_standin() -> Arc<Standin> {
    Arc::new(
        Standin::open(None, Some(key().verifying_key()))
            .unwrap()
            .turso_model(true),
    )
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
    let (status, v) = pipeline(&db, Some(&ro), json!([exec("select 1 as one")]));
    assert_eq!(status, 200, "{v}");
    assert_eq!(
        v["results"][0]["type"], "ok",
        "a read-only token reads: {v}"
    );
    // sqld: a token with NO `a` claim is full access, one whose `a` it does not know is no token (401)
    let noa = token(&key(), &json!({"exp": azinit::util::now() + 60}));
    let (status, v) = pipeline(
        &db,
        Some(&noa),
        json!([exec("create table w2 (x integer)")]),
    );
    assert_eq!(status, 200, "no `a` claim: {v}");
    for a in ["bogus", "read-only", "RO", "", "admin"] {
        let odd = token(&key(), &json!({"a": a, "exp": azinit::util::now() + 60}));
        assert_eq!(
            pipeline(&db, Some(&odd), json!([exec("select 1")])).0,
            401,
            "a = {a:?}"
        );
    }
    // and does not write: sqld refuses the whole request, HTTP 403, where the stand-in of before
    // answered 200 with a statement error for the write (ARCH31-4a (b): it is the 403 that sqld
    // sends and that the nodes' client reads as refused credentials)
    let (status, v) = pipeline(
        &db,
        Some(&ro),
        json!([exec("select 1 as one"), exec("create table w (x integer)")]),
    );
    assert_eq!(status, 403, "{v}");
    assert_eq!(
        v,
        json!({ "error": FORBIDDEN_WRITE }),
        "no result of the read"
    );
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
    let schema = azlin_proto::schema::all();
    let n = c.apply_schema(schema).await.unwrap();
    assert!(n > 20, "{n} statements");
    assert_eq!(
        c.apply_schema(schema).await.unwrap(),
        n,
        "again: nothing breaks"
    );
    let info = c.query("pragma table_info(drives)", vec![]).await.unwrap();
    assert!(!info.is_empty(), "the tables are there");
}

/// CHAOSBLOCK28 release-rollback: `profile register` of a profile an image covers, with the same
/// hardware, goes through - the second release's publish re-registers its profile, and the
/// frozen-profile trigger refused any upsert that named the frozen columns, changed or not. A
/// changed device set is still refused.
#[tokio::test]
async fn re_registering_a_covered_profile_unchanged_is_taken_and_changed_hardware_refused() {
    use crate::ctl::profiles;
    let db = standin();
    let c = client(&db, Some(rw()));
    c.apply_schema(azlin_proto::schema::all()).await.unwrap();
    let mut p = profiles::get("t640-x86-v4-xfs12disk").unwrap();
    p.draft = false;
    let row =
        |existing: Option<(&str, bool)>| profiles::register_row(&p, "t", "c", 1, existing).unwrap();
    c.execute_many(&[row(None)]).await.unwrap();
    c.execute(
        "insert into images(image_slug, version, arch, cpu_baseline, kernel_size, kernel_sha256, manifest, \
         manifest_sha256, uploaded_at, uploaded_by) values(?, 'v1', 'x86', 'v1', 0, '', '{}', '', 1, 'k')",
        azlin_proto::args![p.slug.clone()],
    )
    .await
    .unwrap();
    c.execute(
        "insert into image_profiles(image_id, slug, devices_sha256) values((select id from images), ?, ?)",
        azlin_proto::args![p.slug.clone(), p.devices_sha256()],
    )
    .await
    .unwrap();
    let sha = p.devices_sha256();
    c.execute_many(&[row(Some((&sha, true)))])
        .await
        .expect("the same hardware registers again under a covering image");
    let changed = c
        .execute(
            "update hw_profiles set devices = devices || 'x', devices_sha256 = 'other' where slug = ?",
            azlin_proto::args![p.slug.clone()],
        )
        .await;
    assert!(
        format!("{changed:?}").contains("changed hardware needs a new slug"),
        "{changed:?}"
    );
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
            let bytes = azinit::util::http::bytes_capped(r, azinit::util::http::ANSWER_MAX)
                .await
                .map_err(|e| e.to_string())?;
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
        OverHttp(azinit::util::http::build_client(
            std::time::Duration::from_secs(30),
        )),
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
    let anonymous = Client::new(
        OverHttp(azinit::util::http::build_client(
            std::time::Duration::from_secs(30),
        )),
        &base,
        None,
    );
    let refused = anonymous.query("select 1", vec![]).await.unwrap_err();
    assert!(matches!(refused, HranaError::Http(401, _)), "{refused}");
}

// ---- the control plane's statements against the control schema on the stand-in -------------------

const NOW: i64 = 1_790_000_000;
const DAY: i64 = 86_400;

/// A stand-in with the control schema, one block and `nodes` in it.
async fn control_db(nodes: &[i64]) -> (Arc<Standin>, Client<Direct>) {
    let db = standin();
    let c = client(&db, Some(rw()));
    c.apply_schema(azlin_proto::schema::all()).await.unwrap();
    c.execute(
        "insert into blocks(id, name, endpoint, box_pubkey, created_at) values(1, 'b1', 'http://b1', 'x', 0)",
        vec![],
    )
    .await
    .unwrap();
    for (slot, id) in nodes.iter().enumerate() {
        c.execute(
            "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(?, 1, ?, ?, 'x', 'x', 'h:1', 'http://n', 0)",
            vec![
                Value::Integer(*id),
                Value::Integer(slot as i64),
                Value::Text(format!("n{id}")),
            ],
        )
        .await
        .unwrap();
    }
    (db, c)
}

async fn event(c: &Client<Direct>, node: i64, at: i64, level: &str, kind: &str) {
    c.execute(
        "insert into node_events(node_id, at, level, kind, message) values(?,?,?,?,'x')",
        vec![
            Value::Integer(node),
            Value::Integer(at),
            Value::Text(level.into()),
            Value::Text(kind.into()),
        ],
    )
    .await
    .unwrap();
}

/// TESTREVIEW27 watcher_rows_tests.rs:233: the watcher's events query, run on the control
/// schema, reads the metadata disk's `disk_full` (error level) and not a data disk's (a
/// warning): node 1's data disk filled, node 2's metadata disk did; only node 2 pages
/// `meta-disk-full`. The old test checked the SQL's text.
#[tokio::test]
async fn a_data_disks_disk_full_is_not_a_meta_disk_page() {
    use azlin_proto::alerts::{self, Alert};
    let (_db, c) = control_db(&[1, 2]).await;
    event(&c, 1, NOW - 3600, "warn", "disk_full").await;
    event(&c, 2, NOW - 3600, "error", "disk_full").await;
    let t = azlin_proto::watcher::read_tables(&c, NOW).await.unwrap();
    assert!(t.missing.is_empty(), "{:?}", t.missing);
    assert_eq!(t.events.rows.len(), 1, "{:?}", t.events.rows);
    let f = azlin_proto::watcher::facts_from(&t, NOW, azlin_proto::units::Secs::new(120), None);
    let at = |id: i64| {
        f.nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| n.meta_disk_full_at)
    };
    assert_eq!(at(1), Some(None), "a data disk's disk_full is a warning");
    assert_eq!(at(2), Some(Some(NOW - 3600)));
    let keys: Vec<String> = alerts::evaluate(&f).iter().map(Alert::key).collect();
    assert!(keys.iter().any(|k| k == "meta-disk-full:n2"), "{keys:?}");
    assert!(!keys.iter().any(|k| k == "meta-disk-full:n1"), "{keys:?}");
}

/// TESTREVIEW27 watcher_rows_tests.rs:637: on a populated database with the current schema
/// the watcher reads through the current queries, not the older-schema fallbacks the mock's
/// empty answers ran: a node's token is its own report (node_status.token_until) before the
/// newest one delivered, a node without a report falls back to the delivered one, and a run
/// over it has no problem.
#[tokio::test]
async fn a_populated_database_reads_through_the_current_queries() {
    let (_db, c) = control_db(&[1, 2, 3]).await;
    // every node beats (no node or block is down); node 1 reports its token, the others do not. A heartbeat
    // carries its counts (the missing pieces, the list of failed disks - empty: none): a row without them is a
    // node whose repair and disk rules are blind, which a run says as a problem (X-AR3-ND2)
    for (node, until) in [
        (1, Value::Integer(NOW + 10 * DAY)),
        (2, Value::Null),
        (3, Value::Null),
    ] {
        c.execute(
            "insert into node_status(node_id, release, reported_at, ready, token_until, missing_pieces, failed_disks) values(?, 'v1', ?, 1, ?, 0, '')",
            vec![Value::Integer(node), Value::Integer(NOW - 30), until],
        )
        .await
        .unwrap();
    }
    for (node, until) in [(1, NOW + 30 * DAY), (2, NOW + 20 * DAY)] {
        c.execute(
            "insert into node_tokens(node_id, not_after, sealed, created_at) values(?, ?, 'x', ?)",
            vec![
                Value::Integer(node),
                Value::Integer(until),
                Value::Integer(NOW - DAY),
            ],
        )
        .await
        .unwrap();
    }
    event(&c, 1, NOW - 600, "error", "piece_lost").await;
    let t = azlin_proto::watcher::read_tables(&c, NOW).await.unwrap();
    assert!(t.missing.is_empty(), "{:?}", t.missing);
    assert!(
        t.tokens.cols.iter().any(|c| c == "token_until"),
        "the current tokens query: {:?}",
        t.tokens.cols
    );
    assert_eq!(t.nodes.rows.len(), 3);
    assert_eq!(t.status.rows.len(), 3);
    let f = azlin_proto::watcher::facts_from(&t, NOW, azlin_proto::units::Secs::new(120), None);
    let node = |id: i64| f.nodes.iter().find(|n| n.id == id).cloned().unwrap();
    assert_eq!(node(1).token_until, Some(NOW + 10 * DAY), "its own report");
    assert_eq!(
        node(2).token_until,
        Some(NOW + 20 * DAY),
        "the delivered one"
    );
    assert_eq!(node(1).reported_at, Some(NOW - 30));
    assert_eq!(node(1).piece_lost_at, Some(NOW - 600));
    let out = azlin_proto::watcher::run_once(&c, NOW, None).await.unwrap();
    assert!(out.problems.is_empty(), "{:?}", out.problems);
    let lost = azlin_proto::alerts::key_of(azlin_proto::alerts::Class::ChunksLost, Some(1), None);
    assert!(
        out.opened.iter().any(|a| a.key() == lost),
        "{lost}: {:?}",
        out.opened.iter().map(|a| a.key()).collect::<Vec<_>>()
    );
}

/// A node whose clock is `skew` seconds off writes a paged event the way the node does
/// (`node_event_once`), and the watcher reads it on the control schema at the database's real now.
async fn skewed_event_facts(
    skew: i64,
) -> (i64, azlin_proto::alerts::Facts, azlin_proto::hrana::Rows) {
    use azlin_proto::units::{NodeClock, UnixSecs};
    let (_db, c) = control_db(&[1]).await;
    let now = azinit::util::now();
    c.execute_many(&[azlin_proto::stmts::node_event_once(
        1,
        UnixSecs::<NodeClock>::new(now + skew),
        "error",
        "piece_lost",
        "x",
        1,
    )])
    .await
    .unwrap();
    let t = azlin_proto::watcher::read_tables(&c, now).await.unwrap();
    assert!(t.missing.is_empty(), "{:?}", t.missing);
    let f = azlin_proto::watcher::facts_from(&t, now, azlin_proto::units::Secs::new(120), None);
    (now, f, t.events)
}

/// REVIEW28 B2-7: a node stamps an event with its own clock, and the watcher judged the window by
/// that stamp: a clock six hours ahead was hidden by the clock-ahead bound (the fault never paged,
/// and showed when the bound passed), one three days behind fell out of the window. The node's
/// statement carries the database's receipt now, and the watcher reads the event by it.
#[tokio::test]
async fn b2_7_an_event_a_node_stamped_six_hours_ahead_pages_from_its_receipt() {
    let (now, f, events) = skewed_event_facts(6 * 3600).await;
    assert_eq!(
        events.rows.len(),
        1,
        "read by its receipt: {:?}",
        events.rows
    );
    let at = f.nodes[0]
        .piece_lost_at
        .expect("the event reaches the facts");
    assert!(
        (at - now).abs() <= 5,
        "{at}: the receipt, not the node's {}",
        now + 6 * 3600
    );
}

#[tokio::test]
async fn b2_7_an_event_a_node_stamped_three_days_behind_is_read_by_its_receipt() {
    let (now, f, events) = skewed_event_facts(-3 * DAY).await;
    assert_eq!(events.rows.len(), 1, "{:?}", events.rows);
    let at = f.nodes[0]
        .piece_lost_at
        .expect("the event reaches the facts");
    assert!((at - now).abs() <= 5, "{at}");
}

/// A row from before the receipts has only the node's stamp, and is judged by it as it was: inside
/// the window it counts, past the clock-ahead bound it does not.
#[tokio::test]
async fn b2_7_an_event_from_before_the_receipts_is_judged_by_its_own_stamp() {
    let (_db, c) = control_db(&[1, 2]).await;
    let now = azinit::util::now();
    event(&c, 1, now - 600, "error", "piece_lost").await;
    event(&c, 2, now + 6 * 3600, "error", "piece_lost").await;
    let t = azlin_proto::watcher::read_tables(&c, now).await.unwrap();
    let f = azlin_proto::watcher::facts_from(&t, now, azlin_proto::units::Secs::new(120), None);
    let at = |id: i64| f.nodes.iter().find(|n| n.id == id).map(|n| n.piece_lost_at);
    assert_eq!(at(1), Some(Some(now - 600)));
    assert_eq!(at(2), Some(None), "past the clock-ahead bound");
}

/// REVIEW28 B2-7: a node's boot row is aged on the database's clock. A node whose clock runs six
/// hours behind started its update 45 minutes ago by every clock but its own; by its own it began six
/// hours and 45 minutes ago and `upgrade-stuck` opened at once. The row's start is its receipt less the
/// span the node measured, and the newest boot is the one received last.
#[tokio::test]
async fn b2_7_a_boot_row_is_aged_by_its_receipt() {
    let (_db, c) = control_db(&[1]).await;
    let now = azinit::util::now();
    let behind = 6 * 3600;
    c.execute(
        "insert into node_boot(node_id, boot_id, started_at, updated_at, phase, release, upgrade, clock_ok, lines, dropped, received_at) \
         values(1, 'b1', ?1, ?2, 'net', 'v1', 'pending:v2', 1, 0, 0, ?3)",
        vec![
            Value::Integer(now - behind - 2700),
            Value::Integer(now - behind - 10),
            Value::Integer(now - 10),
        ],
    )
    .await
    .unwrap();
    // an older boot of the same node whose own clock says it was the newest
    c.execute(
        "insert into node_boot(node_id, boot_id, started_at, updated_at, phase, release, upgrade, clock_ok, lines, dropped, received_at) \
         values(1, 'b0', ?1, ?2, 'serving', 'v1', null, 1, 0, 0, ?3)",
        vec![
            Value::Integer(now + 3600),
            Value::Integer(now + 3700),
            Value::Integer(now - 86_400),
        ],
    )
    .await
    .unwrap();
    let t = azlin_proto::watcher::read_tables(&c, now).await.unwrap();
    assert_eq!(t.boots.rows.len(), 1, "one newest boot: {:?}", t.boots.rows);
    let b = t.boots.first().unwrap();
    assert_eq!(b.str("boot_id"), "b1", "the one received last");
    assert_eq!(b.i64("updated_at"), now - 10, "its receipt");
    assert_eq!(
        b.i64("started_at"),
        now - 2700,
        "the receipt less the span its own clock measured (2690 s)"
    );
}

/// REVIEW28 B2-7: the SMART samples of the last three hours are the rows received in them; a node's
/// clock that put its hourly sample five hours back (or ahead) neither hides the growth of its
/// pending sectors nor invents it.
#[tokio::test]
async fn b2_7_a_smart_sample_is_read_by_its_receipt() {
    let (_db, c) = control_db(&[1]).await;
    let now = azinit::util::now();
    for (disk, at, received) in [
        ("sda", now - 5 * 3600, Some(now - 100)),
        ("sdb", now - 100, None),
        ("sdc", now - 100, Some(now - 5 * 3600)),
    ] {
        c.execute(
            "insert into disk_health(node_id, disk, at, healthy, pending, reallocated, received_at) values(1, ?, ?, 1, 0, 0, ?)",
            vec![
                Value::Text(disk.into()),
                Value::Integer(at),
                received.map_or(Value::Null, Value::Integer),
            ],
        )
        .await
        .unwrap();
    }
    let t = azlin_proto::watcher::read_tables(&c, now).await.unwrap();
    let mut disks: Vec<String> = t.smart.iter().map(|r| r.str("disk")).collect();
    disks.sort();
    assert_eq!(
        disks,
        ["sda", "sdb"],
        "sda by its receipt, sdb (no receipt) by its stamp, sdc received five hours ago: out"
    );
}

/// TESTREVIEW27 watcher_rows_tests.rs:696: `silence expire` on the control schema moves the
/// live silence's end to now and touches nothing else - not another silence, not one that
/// already ended (its end stays where it was). Swapped arguments would end the wrong one or
/// none; the old test checked only the SQL's text.
#[tokio::test]
async fn expire_moves_ends_at_to_now_only_for_a_live_silence() {
    use azlin_proto::{alerts, watcher};
    let (_db, c) = control_db(&[7]).await;
    let silence = |reason: &str, starts: i64, secs: i64| {
        alerts::Silence::new(
            0,
            vec![alerts::Matcher::parse("node=7").unwrap()],
            starts,
            azlin_proto::units::Secs::new(secs as u64),
            reason,
            "felix",
        )
        .unwrap()
    };
    let mut ids = Vec::new();
    for s in [
        silence("live", NOW, 14 * DAY),
        silence("other", NOW, 14 * DAY),
        silence("ended", NOW - 3 * DAY, DAY),
    ] {
        let r = c
            .execute_many(&[watcher::silence_insert_stmt(&s, NOW)])
            .await
            .unwrap();
        ids.push(r[0].rows[0][0].clone());
    }
    let id = |i: usize| match &ids[i] {
        Value::Integer(n) => *n,
        v => panic!("{v:?}"),
    };
    let at = NOW + 60;
    let changed = c
        .execute_many(&[watcher::silence_expire_stmt(id(0), at)])
        .await
        .unwrap();
    assert_eq!(changed[0].affected_rows, 1);
    let ended = c
        .execute_many(&[watcher::silence_expire_stmt(id(2), at)])
        .await
        .unwrap();
    assert_eq!(ended[0].affected_rows, 0, "an ended silence is not moved");
    let ends = |i: usize| {
        let c = &c;
        let n = id(i);
        async move {
            let r = c
                .query(
                    "select ends_at from alert_silences where id = ?",
                    vec![Value::Integer(n)],
                )
                .await
                .unwrap();
            r.rows[0][0].clone()
        }
    };
    assert_eq!(ends(0).await, Value::Integer(at));
    assert_eq!(ends(1).await, Value::Integer(NOW + 14 * DAY));
    assert_eq!(ends(2).await, Value::Integer(NOW - 2 * DAY));
    let live = c
        .query(watcher::SILENCES_SQL, vec![Value::Integer(at + 1)])
        .await
        .unwrap();
    let back = watcher::silences_from(&live);
    assert_eq!(
        back.iter().map(|s| s.reason.as_str()).collect::<Vec<_>>(),
        ["other"]
    );
}

/// TESTREVIEW27 acme_tests.rs:750: a node's second certificate request replaces its first on
/// the control schema (one row per node, the second's fields), and so does its second
/// certificate; another node's rows stay. The old test pinned the SQL's text.
#[tokio::test]
async fn a_second_request_replaces_the_first() {
    use azlin_proto::acme::node::{node_cert_upsert, TlsRequest};
    let (_db, c) = control_db(&[3, 4]).await;
    let req = |node: i64, names: &str, at: i64| TlsRequest {
        node_id: node,
        csr_pem: format!("CSR {node} {at}"),
        key_sha256: format!("{at:064x}"),
        names: names.into(),
        created_at: at,
        sig: format!("sig {at}"),
    };
    let stmts = [
        req(3, "n3.a", NOW).upsert(),
        req(4, "n4.a", NOW).upsert(),
        req(3, "n3.a,b1.a", NOW + 60).upsert(),
        node_cert_upsert(3, "PEM1", "k1", "n3.a", NOW, NOW + 90 * DAY, NOW),
        node_cert_upsert(4, "PEM4", "k4", "n4.a", NOW, NOW + 90 * DAY, NOW),
        node_cert_upsert(
            3,
            "PEM2",
            "k2",
            "n3.a,b1.a",
            NOW + 60,
            NOW + 91 * DAY,
            NOW + 60,
        ),
    ];
    c.execute_many(&stmts).await.unwrap();
    let rows = |sql: &str| {
        let c = &c;
        let sql = sql.to_string();
        async move { c.query(&sql, vec![]).await.unwrap().rows }
    };
    assert_eq!(
        rows("select node_id, names, created_at, sig from tls_requests order by node_id").await,
        vec![
            vec![
                Value::Integer(3),
                Value::Text("n3.a,b1.a".into()),
                Value::Integer(NOW + 60),
                Value::Text(format!("sig {}", NOW + 60)),
            ],
            vec![
                Value::Integer(4),
                Value::Text("n4.a".into()),
                Value::Integer(NOW),
                Value::Text(format!("sig {NOW}")),
            ],
        ]
    );
    assert_eq!(
        rows("select node_id, cert_pem, key_sha256, names, not_after from tls_node_certs order by node_id").await,
        vec![
            vec![
                Value::Integer(3),
                Value::Text("PEM2".into()),
                Value::Text("k2".into()),
                Value::Text("n3.a,b1.a".into()),
                Value::Integer(NOW + 91 * DAY),
            ],
            vec![
                Value::Integer(4),
                Value::Text("PEM4".into()),
                Value::Text("k4".into()),
                Value::Text("n4.a".into()),
                Value::Integer(NOW + 90 * DAY),
            ],
        ]
    );
}

/// C04 (M10), THE TURSO MODEL (`Standin::turso_model`, off by default; ARCH31-4a relabelled it): a node's
/// token names the tables it reaches, as Turso's Platform API mints it, and the model holds it to them
/// as the owner supposes Turso Cloud does - nobody has seen that enforced, and the pinned sqld does not
/// do it (X-DELTA-ARCH31-1): it reads what it may read and writes what it may write, every other
/// statement is refused when it is prepared (the table named), nothing a refused statement asked for
/// happened, and the operator's token, in the pipelines after, is held to none of it. It proves the
/// model; `arch31_4a_the_default_stand_in_lets_a_node_token_write_every_table_as_sqld_does` is what
/// sqld does.
#[tokio::test]
async fn c04_model_a_node_token_reaches_only_the_tables_it_names() {
    let db = model_standin();
    let admin = client(&db, Some(rw()));
    for sql in [
        "create table nodes (id integer primary key, name text)",
        "create table node_status (node_id integer primary key, at integer)",
        "create table checkouts (id text primary key, euros integer)",
        "insert into nodes(id, name) values(1, 'n1')",
        "insert into checkouts(id, euros) values('c1', 500)",
    ] {
        admin.execute(sql, vec![]).await.unwrap();
    }
    let node = token(
        &key(),
        &json!({
            "a": "rw",
            "exp": azinit::util::now() + 3600,
            "sub": "n1",
            "fine_grained_permissions": [
                {"t": ["nodes"], "a": ["data_read"]},
                {"t": ["node_status"], "a": ["data_read", "data_add", "data_update", "data_delete"]},
            ],
        }),
    );
    let n = client(&db, Some(node));
    // what it may: its reads and its writes
    let rows = n
        .query("select name from nodes where id = 1", vec![])
        .await
        .unwrap();
    assert_eq!(rows.first().map(|r| r.str("name")).as_deref(), Some("n1"));
    n.execute("insert into node_status(node_id, at) values(1, 7)", vec![])
        .await
        .unwrap();
    n.execute("update node_status set at = 8 where node_id = 1", vec![])
        .await
        .unwrap();
    let at = admin
        .query("select at from node_status where node_id = 1", vec![])
        .await
        .unwrap();
    assert_eq!(at.first().map(|r| r.i64("at")), Some(8), "the node's write");
    // what it may not: a table it was not given, a write where it only reads
    for (sql, action, table) in [
        ("select euros from checkouts", "data_read", "checkouts"),
        (
            "select count(*) as n from checkouts",
            "data_read",
            "checkouts",
        ),
        (
            "update nodes set name = 'x' where id = 1",
            "data_update",
            "nodes",
        ),
        (
            "insert into nodes(id, name) values(2, 'n2')",
            "data_add",
            "nodes",
        ),
        ("delete from nodes where id = 1", "data_delete", "nodes"),
    ] {
        let err = n.execute(sql, vec![]).await.unwrap_err().to_string();
        assert!(
            err.contains(&format!("may not {action} on the table {table}")),
            "{sql}: {err}"
        );
    }
    let err = n
        .execute("create table own (x integer)", vec![])
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("changes no schema"), "{err}");
    // nothing it was refused happened
    let nodes = admin
        .query("select id, name from nodes order by id", vec![])
        .await
        .unwrap();
    assert_eq!(nodes.rows.len(), 1, "no node added or deleted");
    assert_eq!(nodes.first().map(|r| r.str("name")).as_deref(), Some("n1"));
    let own = admin
        .query("select name from sqlite_master where name = 'own'", vec![])
        .await
        .unwrap();
    assert!(own.rows.is_empty(), "no table made");
    // the operator's token, after the node's pipelines, reads and changes everything
    let paid = admin
        .query("select euros from checkouts", vec![])
        .await
        .unwrap();
    assert_eq!(paid.first().map(|r| r.i64("euros")), Some(500));
    admin
        .execute("create table later (x integer)", vec![])
        .await
        .unwrap();
}

/// THE TURSO MODEL: a table that the token does not name is not reached through a name the sender made
/// up. SQLite asks the authorizer in the name of the subquery then (`x` below), and the model took
/// every name for a trigger of the schema: it let the read through. A trigger still does its own
/// work for a writer who may not touch the table the trigger writes.
#[tokio::test]
async fn s1005_model_a_named_subquery_reaches_no_table_the_token_does_not_name() {
    let db = model_standin();
    let admin = client(&db, Some(rw()));
    for sql in [
        "create table nodes (id integer primary key, name text)",
        "create table node_status (node_id integer primary key, at integer)",
        "create table checkouts (id text primary key, euros integer)",
        "create table seen (node_id integer)",
        "create trigger note_status after insert on node_status begin insert into seen(node_id) select id from nodes where id = new.node_id; end",
        "create view paid as select euros from checkouts",
        "insert into nodes(id, name) values(1, 'n1')",
        "insert into checkouts(id, euros) values('c1', 500)",
    ] {
        admin.execute(sql, vec![]).await.unwrap();
    }
    let node = token(
        &key(),
        &json!({
            "a": "rw",
            "exp": azinit::util::now() + 3600,
            "sub": "n1",
            "fine_grained_permissions": [
                {"t": ["nodes", "paid"], "a": ["data_read"]},
                {"t": ["node_status"], "a": ["data_read", "data_add"]},
            ],
        }),
    );
    let n = client(&db, Some(node));
    for sql in [
        "with x as (select euros from checkouts) select euros from x",
        "with x as materialized (select euros from checkouts) select euros from x",
        "with x as (select count(*) as n from checkouts) select n from x",
        "with x as materialized (select euros from checkouts) select count(*) from x",
        "select count(*) from checkouts",
        "with a as (select euros from checkouts), b as (select euros from a) select euros from b",
        "with recursive x(e) as (select euros from checkouts union all select e + 1 from x where e < 502) select e from x",
        "select x.euros from (select euros from checkouts) as x",
        "select euros from (select euros from checkouts)",
        "select name, (select max(euros) from checkouts) as m from nodes",
        // under the name of a trigger, however it is written
        "with note_status as (select euros from checkouts) select euros from note_status",
        "with \"NOTE_status\" as (select euros from checkouts) select euros from [note_STATUS]",
        // a view the token may read, on a table it may not
        "select euros from paid",
        // and in a statement that writes
        "insert into node_status(node_id, at) with x as (select euros from checkouts) select 7, euros from x",
    ] {
        let err = match n.query(sql, vec![]).await {
            Ok(rows) => panic!("{sql}: gave {} rows", rows.rows.len()),
            Err(e) => e.to_string(),
        };
        assert!(
            err.contains("may not data_read on the table checkouts"),
            "{sql}: {err}"
        );
    }
    // a named subquery on tables the token names is read, whole and counted
    for (sql, want) in [
        ("with x as (select id from nodes) select id as v from x", 1),
        (
            "with a as (select id from nodes), b as (select count(*) as v from a) select v from b",
            1,
        ),
        (
            "with x as (select id from nodes) select count(*) as v from x",
            1,
        ),
        // SQLite keeps these subqueries as they are, and asks about the reading of `x` itself
        (
            "with x as materialized (select id from nodes) select count(*) as v from x",
            1,
        ),
        (
            "with x as (select id from nodes limit 5) select count(*) as v from x",
            1,
        ),
    ] {
        let rows = n.query(sql, vec![]).await.expect(sql);
        assert_eq!(rows.first().map(|r| r.i64("v")), Some(want), "{sql}");
    }
    // the trigger writes `seen`, which the token does not name; the sender cannot
    n.execute("insert into node_status(node_id, at) values(1, 7)", vec![])
        .await
        .expect("the trigger does its own work");
    let seen = admin
        .query("select count(*) as v from seen", vec![])
        .await
        .unwrap();
    assert_eq!(seen.first().map(|r| r.i64("v")), Some(1));
    let err = n
        .execute("insert into seen(node_id) values(9)", vec![])
        .await
        .expect_err("a table the token does not name")
        .to_string();
    assert!(err.contains("may not data_add on the table seen"), "{err}");
}

/// THE TURSO MODEL: a token whose permissions do not read is no token: refused at the door, never taken as one
/// without limits. (sqld reads no such claim and takes the token: the default stand-in does the same,
/// `arch31_4a_a_claim_that_does_not_read_is_ignored_by_default_and_refused_in_the_model`.)
#[test]
fn c04_model_a_token_with_permissions_that_do_not_read_is_refused() {
    let db = model_standin();
    let bad = token(
        &key(),
        &json!({"a": "rw", "exp": azinit::util::now() + 60, "fine_grained_permissions": {"t": "nodes"}}),
    );
    let (status, v) = pipeline(&db, Some(&bad), json!([exec("select 1")]));
    assert_eq!(status, 401, "{v}");
    assert!(
        v["error"]
            .as_str()
            .unwrap_or_default()
            .contains("fine_grained_permissions"),
        "{v}"
    );
}

/// ARCH31-4a (b), RED on the stand-in of before: the claim of a node's token is not read, as sqld does not
/// read it, so the cells the model refuses (`c04_model_a_node_token_reaches_only_the_tables_it_names`: a
/// table the claim does not name, a write where it only reads, DDL) all go through and happen. It
/// failed on the old code at the first of them, `update nodes ..` ("may not data_update on the table nodes").
#[tokio::test]
async fn arch31_4a_the_default_stand_in_lets_a_node_token_write_every_table_as_sqld_does() {
    let db = standin();
    let admin = client(&db, Some(rw()));
    for sql in [
        "create table nodes (id integer primary key, name text)",
        "create table node_status (node_id integer primary key, at integer)",
        "create table checkouts (id text primary key, euros integer)",
        "insert into nodes(id, name) values(1, 'n1')",
        "insert into checkouts(id, euros) values('c1', 500)",
    ] {
        admin.execute(sql, vec![]).await.unwrap();
    }
    let node = token(
        &key(),
        &json!({
            "a": "rw",
            "exp": azinit::util::now() + 3600,
            "sub": "n1",
            "fine_grained_permissions": [
                {"t": ["nodes"], "a": ["data_read"]},
                {"t": ["node_status"], "a": ["data_read", "data_add", "data_update", "data_delete"]},
            ],
        }),
    );
    let n = client(&db, Some(node));
    let paid = n
        .query("select euros from checkouts", vec![])
        .await
        .expect("a table the claim does not name is read");
    assert_eq!(paid.first().map(|r| r.i64("euros")), Some(500));
    assert_eq!(
        n.execute("update nodes set name = 'x' where id = 1", vec![])
            .await
            .expect("a table the claim names to read is updated"),
        1
    );
    n.execute("insert into nodes(id, name) values(2, 'n2')", vec![])
        .await
        .expect("inserted");
    n.execute("delete from checkouts where id = 'c1'", vec![])
        .await
        .expect("a table the claim does not name is deleted from");
    n.execute("create table own (x integer)", vec![])
        .await
        .expect("DDL");
    // and every one of them happened
    let names = admin
        .query("select name from nodes order by id", vec![])
        .await
        .unwrap();
    assert_eq!(
        names.iter().map(|r| r.str("name")).collect::<Vec<_>>(),
        ["x", "n2"]
    );
    let left = admin
        .query("select count(*) as n from checkouts", vec![])
        .await
        .unwrap();
    assert_eq!(left.first().map(|r| r.i64("n")), Some(0));
    let own = admin
        .query("select name from sqlite_master where name = 'own'", vec![])
        .await
        .unwrap();
    assert_eq!(own.rows.len(), 1, "the node's table is there");
}

/// ARCH31-4a (b): a claim that does not read is ignored by default - sqld has no claim to read - and is no
/// token in the Turso model.
#[test]
fn arch31_4a_a_claim_that_does_not_read_is_ignored_by_default_and_refused_in_the_model() {
    let bad = token(
        &key(),
        &json!({"a": "rw", "exp": azinit::util::now() + 60, "fine_grained_permissions": {"t": "nodes"}}),
    );
    let (status, v) = pipeline(&standin(), Some(&bad), json!([exec("select 1")]));
    assert_eq!(status, 200, "ignored, as sqld ignores it: {v}");
    let (status, _) = pipeline(&model_standin(), Some(&bad), json!([exec("select 1")]));
    assert_eq!(status, 401, "the model refuses it");
}

/// ARCH31-4a (b), RED on the stand-in of before (it answered 200 with a statement error for the write): a
/// token with the whole-database claim `"a": "ro"` is refused a request that would write with HTTP 403 and
/// sqld's words, WHOLE - the reads of its pipeline are not answered - for every kind of write the review
/// ran on sqld (ARCH29 9.10.8 (a)); it reads, and the same holds in the Turso model. What it is not
/// refused: reads, `pragma table_info`, `explain`, a transaction's control, a batch or a sequence of reads.
#[tokio::test]
async fn arch31_4a_a_read_only_token_is_refused_a_whole_request_with_403_and_sqlds_words() {
    let batch = |sqls: &[&str]| json!({"type": "batch", "batch": {"steps": sqls.iter().map(|q| json!({"stmt": {"sql": q, "args": []}})).collect::<Vec<_>>()}});
    let writes: Vec<(&str, Json)> = vec![
        (
            "insert",
            json!([exec("insert into t(id, v) values (3, 'c')")]),
        ),
        ("update", json!([exec("update t set v = 'z'")])),
        (
            "update of a rowid",
            json!([exec("update t set rowid = 99 where id = 1")]),
        ),
        ("delete", json!([exec("delete from t")])),
        (
            "insert or replace",
            json!([exec("insert or replace into t(id, v) values (1, 'F')")]),
        ),
        (
            "replace",
            json!([exec("replace into t(id, v) values (1, 'F')")]),
        ),
        (
            "upsert",
            json!([exec(
                "insert into t(id, v) values (1, 'F') on conflict(id) do update set v = 'F'"
            )]),
        ),
        (
            "with .. insert",
            json!([exec(
                "with x as (select 5 as id) insert into t(id, v) select id, 'w' from x"
            )]),
        ),
        ("create table", json!([exec("create table z (x)")])),
        ("alter table", json!([exec("alter table t add column w")])),
        (
            "a pragma that writes",
            json!([exec("pragma user_version = 7")]),
        ),
        (
            "an insert into a table that is not there",
            json!([exec("insert into ctl_write_probe(x) values (1)")]),
        ),
        (
            "a write after reads",
            json!([
                exec("select 1"),
                exec("insert into t(id, v) values (3, 'c')"),
                exec("select 2")
            ]),
        ),
        (
            "begin, insert, rollback",
            json!([
                exec("begin"),
                exec("insert into t(id, v) values (3, 'c')"),
                exec("rollback")
            ]),
        ),
        (
            "a batch with an insert",
            json!([batch(&[
                "begin",
                "insert into t(id, v) values (3, 'c')",
                "commit"
            ])]),
        ),
        (
            "a sequence with an insert",
            json!([{"type": "sequence", "sql": "select 1; insert into t(id, v) values (3, 'c')"}]),
        ),
    ];
    let reads: Vec<(&str, Json)> = vec![
        ("select", json!([exec("select * from t")])),
        ("pragma table_info", json!([exec("pragma table_info(t)")])),
        ("explain", json!([exec("explain select * from t")])),
        (
            "begin, select, rollback",
            json!([exec("begin"), exec("select 1"), exec("rollback")]),
        ),
        (
            "a batch of reads",
            json!([batch(&["select 1", "select 2"])]),
        ),
        (
            "a sequence of reads",
            json!([{"type": "sequence", "sql": "select 1; select 2"}]),
        ),
    ];
    for db in [standin(), model_standin()] {
        let admin = client(&db, Some(rw()));
        let (_, setup) = pipeline(
            &db,
            Some(&rw()),
            json!([
                exec("create table t (id integer primary key, v text)"),
                exec("insert into t(id, v) values (1, 'a'), (2, 'b')")
            ]),
        );
        assert_eq!(setup["results"][0]["type"], "ok", "{setup}");
        let ro = token(&key(), &json!({"a": "ro", "exp": azinit::util::now() + 60}));
        for (what, requests) in &writes {
            let (status, v) = pipeline(&db, Some(&ro), requests.clone());
            assert_eq!(status, 403, "{what}: {v}");
            assert_eq!(
                v,
                json!({ "error": FORBIDDEN_WRITE }),
                "{what}: sqld's body, and no result of the reads before it"
            );
        }
        for (what, requests) in &reads {
            let (status, v) = pipeline(&db, Some(&ro), requests.clone());
            assert_eq!(status, 200, "{what}: {v}");
        }
        // nothing was written: the table is as the operator made it
        let rows = admin
            .query("select id, v from t order by id", vec![])
            .await
            .unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| (r.i64("id"), r.str("v")))
                .collect::<Vec<_>>(),
            [(1, "a".to_string()), (2, "b".to_string())]
        );
    }
}

/// ARCH27 K2-7 (C36): a node sends its event batch again after a lost answer or a failed
/// statement of the batch (control-db-slow saw node_events written twice, so alerts and rollups
/// counted them twice). Sent whole again, or only in part, each event is in node_events once;
/// the plain insert of before writes it again.
#[tokio::test]
async fn k2_7_a_node_event_batch_sent_again_writes_each_event_once() {
    use azlin_proto::stmts::{node_event, node_event_once};
    let db = standin();
    let c = client(&db, Some(rw()));
    c.apply_schema(azlin_proto::schema::all()).await.unwrap();
    let batch = [
        node_event_once(
            7,
            azlin_proto::units::UnixSecs::new(1_000),
            "warn",
            "slow_disk",
            "sda: 900 ms",
            3,
        ),
        node_event_once(
            7,
            azlin_proto::units::UnixSecs::new(1_000),
            "warn",
            "slow_disk",
            "sdb: 900 ms",
            1,
        ),
        node_event_once(
            7,
            azlin_proto::units::UnixSecs::new(1_001),
            "warn",
            "slow_disk",
            "sda: 900 ms",
            3,
        ),
        node_event_once(
            8,
            azlin_proto::units::UnixSecs::new(1_000),
            "warn",
            "slow_disk",
            "sda: 900 ms",
            3,
        ),
    ];
    c.execute_many(&batch).await.unwrap();
    // the answer was lost: the whole batch again, then its tail once more
    c.execute_many(&batch).await.unwrap();
    c.execute_many(&batch[2..]).await.unwrap();
    let count = |sql: &'static str| {
        let c = &c;
        async move {
            c.query(sql, vec![])
                .await
                .unwrap()
                .first()
                .map(|r| r.i64("n"))
        }
    };
    assert_eq!(
        count("select count(*) as n from node_events").await,
        Some(4)
    );
    assert_eq!(
        count("select sum(count) as n from node_events where node_id = 7").await,
        Some(7),
        "3 + 1 + 3, each once"
    );
    // the same event with another count is another row: the queue folded more repeats into it
    c.execute_many(&[node_event_once(
        7,
        azlin_proto::units::UnixSecs::new(1_000),
        "warn",
        "slow_disk",
        "sda: 900 ms",
        4,
    )])
    .await
    .unwrap();
    assert_eq!(
        count("select count(*) as n from node_events").await,
        Some(5)
    );
    // what the node sent before: the retry writes the row again
    let plain = node_event(9, 1_000, "warn", "slow_disk", "sda: 900 ms", 3);
    c.execute_many(std::slice::from_ref(&plain)).await.unwrap();
    c.execute_many(&[plain]).await.unwrap();
    assert_eq!(
        count("select count(*) as n from node_events where node_id = 9").await,
        Some(2)
    );
}

/// ARCH27 C41, THE TURSO MODEL: the watcher got azctl's full-access token. Its own token names its tables
/// (watcher::watcher_permissions), and its whole run goes through on them alone: the rules'
/// reads, its service row, a page's notice marked sent, the status page's reads and the CT
/// check's; a write beside them is refused - by the model (the run's reads and writes pass on sqld too;
/// the refusal is the model's only).
#[tokio::test]
async fn c41_model_the_watchers_run_goes_through_on_its_own_tables_alone() {
    let db = model_standin();
    let admin = client(&db, Some(rw()));
    admin
        .apply_schema(azlin_proto::schema::all())
        .await
        .unwrap();
    let now = azinit::util::now();
    // a test page waits for its notice
    admin
        .execute_many(&[azlin_proto::watcher::test_stmt(
            azlin_proto::units::UnixSecs::new(now),
        )])
        .await
        .unwrap();
    let grants = azlin_proto::watcher::watcher_permissions()["fine_grained_permissions"].clone();
    let w = client(
        &db,
        Some(token(
            &key(),
            &json!({"a": "rw", "exp": now + 90 * 86_400, "sub": "watcher", "fine_grained_permissions": grants}),
        )),
    );
    let out = azlin_proto::watcher::run_once(&w, now, None)
        .await
        .expect("the run on the watcher's own grants");
    assert!(out.problems.is_empty(), "{:?}", out.problems);
    assert!(!out.notices.is_empty(), "the test page's notice is due");
    azlin_proto::watcher::mark_sent(&w, &out.notices, now)
        .await
        .expect("marks what went out");
    let marked = admin
        .query(
            "select count(*) as n from pages where delivered = 1",
            vec![],
        )
        .await
        .unwrap();
    let kinds = admin
        .query("select kind from pages where delivered = 1", vec![])
        .await
        .unwrap();
    assert_eq!(
        marked.first().map(|r| r.i64("n")),
        Some(1),
        "{:?}",
        kinds.iter().map(|r| r.opt_str("kind")).collect::<Vec<_>>()
    );
    let own = admin
        .query("select count(*) as n from service_status", vec![])
        .await
        .unwrap();
    assert_eq!(
        own.first().map(|r| r.i64("n")),
        Some(1),
        "the watcher's own row"
    );
    azlin_proto::watcher::health(&w, now)
        .await
        .expect("the status page's reads");
    azlin_proto::ct::due(&w, now)
        .await
        .expect("the CT check's state");
    azlin_proto::ct::domains(&w)
        .await
        .expect("the CT check's domains");
    let err = w
        .execute("insert into drives(id) values('d_x')", vec![])
        .await
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("may not data_add on the table drives"),
        "{err}"
    );
}

/// TESTROUND29 T14 (dc-down-substitutes): a `block_stats` row stamped in the future - its leader's clock
/// ran ahead - counted in the S3 window until real time had passed it by 15 minutes, and held
/// `s3-errors` open that long after the fault. A row later than the clock-ahead bound is no sample of
/// the last 15 minutes AT THE TIME OF THE READ (REVIEW28 P2-7: it enters the window again when real time
/// reaches it, so the nodes stamp `at` with the database's clock now; this bound guards the rows of a
/// release before that).
#[tokio::test]
async fn a_block_stats_row_from_the_future_is_not_in_the_s3_window() {
    let (_db, c) = control_db(&[1]).await;
    for (at, requests, errors) in [(NOW - 300, 1_000, 0), (NOW + 330, 400, 100)] {
        c.execute(
            "insert into block_stats(block_id, at, requests, errors, p50_ms, p99_ms) values(1, ?, ?, ?, 5, 20)",
            vec![
                Value::Integer(at),
                Value::Integer(requests),
                Value::Integer(errors),
            ],
        )
        .await
        .unwrap();
    }
    let t = azlin_proto::watcher::read_tables(&c, NOW).await.unwrap();
    assert!(t.missing.is_empty(), "{:?}", t.missing);
    let f = azlin_proto::watcher::facts_from(&t, NOW, azlin_proto::units::Secs::new(120), None);
    let s3 = f.blocks.iter().find(|b| b.id == 1).and_then(|b| b.s3);
    assert_eq!(
        s3,
        Some(azlin_proto::alerts::S3Window {
            requests: 1_000,
            errors: 0,
            p99_min_ms: 20,
            samples: 1
        }),
        "only the sample of the last 15 minutes"
    );
    // a stamp inside the clock-ahead bound is a clock a little ahead, and counts
    c.execute(
        "insert into block_stats(block_id, at, requests, errors, p50_ms, p99_ms) values(1, ?, 100, 1, 5, 20)",
        vec![Value::Integer(
            NOW + azlin_proto::alerts::CLOCK_AHEAD_SECS.to_i64(),
        )],
    )
    .await
    .unwrap();
    let t = azlin_proto::watcher::read_tables(&c, NOW).await.unwrap();
    let f = azlin_proto::watcher::facts_from(&t, NOW, azlin_proto::units::Secs::new(120), None);
    let s3 = f.blocks.iter().find(|b| b.id == 1).and_then(|b| b.s3);
    assert_eq!(
        s3.map(|w| (w.requests, w.errors, w.samples)),
        Some((1_100, 1, 2))
    );
}

/// REVIEW28 P2-4: the watcher's bookkeeping batch (the marks, the mute and silence cleanup, its own
/// `service_status` row) is documented as costing "two rules and a line in AzCtl, not the run", but
/// a failure other than a missing table propagated with `?`: on a "database is locked" the run
/// returned an error, the notices it had decided were dropped, the Worker sent nothing and pinged
/// /fail, and a page that was due went out a run later. The notices are returned with a problem.
#[tokio::test]
async fn p2_4_a_failing_bookkeeping_batch_costs_the_marks_not_the_notices() {
    // node 1 never reported and was registered at 0: it is silent past the hour, node-down is due
    let (_db, c) = control_db(&[1]).await;
    // only the watcher's own row fails
    c.execute(
        "create trigger no_service_row before insert on service_status begin select raise(abort, 'database is locked'); end",
        vec![],
    )
    .await
    .unwrap();
    let out = azlin_proto::watcher::run_once(&c, NOW, None)
        .await
        .expect("the run goes on: its notices are decided");
    assert!(
        out.notices.iter().any(|n| n.key == "node-down:n1"),
        "the notice is not lost: {:?}",
        out.notices
    );
    assert!(
        out.problems
            .iter()
            .any(|p| p.text.contains("watcher upkeep")),
        "{:?}",
        out.problems
    );
    assert!(
        !out.healthy(out.notices.len()),
        "the dead-man switch hears /fail for the run"
    );
    // a page that cannot be written is no notice: that failure still fails the run
    let (_db, c) = control_db(&[1]).await;
    c.execute(
        "create trigger no_page before insert on pages begin select raise(abort, 'database is locked'); end",
        vec![],
    )
    .await
    .unwrap();
    let err = azlin_proto::watcher::run_once(&c, NOW, None)
        .await
        .expect_err("a notice rests on its page row");
    assert!(err.to_string().contains("locked"), "{err}");
}

/// REVIEW28 P2-5: the daily report's page was wanted only while no daily-report page of today existed,
/// and the watcher read "today's page" from the pages' opening. The page made itself unwanted: when
/// every channel failed at 07:00, the run at 07:05 found the page open, not wanted, and resolved it
/// unsent, so the day's notice was never retried (ALERTS: "tried again on every run until it does").
/// It counts from the delivery now: the page stays wanted, open and offered again until a channel took
/// it, then it resolves without an all-clear.
#[tokio::test]
async fn p2_5_an_undelivered_daily_report_is_offered_again_until_a_channel_takes_it() {
    use azlin_proto::alerts::{Class, DAILY_REPORT_SECS_OF_DAY};
    let (_db, c) = control_db(&[1]).await;
    let due_at = NOW - NOW.rem_euclid(DAY) + DAILY_REPORT_SECS_OF_DAY;
    let daily = |notices: &[azlin_proto::alerts::Notice]| {
        notices
            .iter()
            .filter(|n| n.class == Class::DailyReport && !n.resolved)
            .count()
    };
    // 07:01: the day's report opens, and the channels fail (nothing is marked sent)
    let first = azlin_proto::watcher::run_once(&c, due_at + 60, None)
        .await
        .unwrap();
    assert_eq!(daily(&first.notices), 1, "{:?}", first.notices);
    // 07:06: the page is open, undelivered, and still wanted: offered again (before: resolved unsent)
    let second = azlin_proto::watcher::run_once(&c, due_at + 360, None)
        .await
        .unwrap();
    assert_eq!(daily(&second.notices), 1, "{:?}", second.notices);
    assert!(
        second.resolved.iter().all(|k| k != "daily-report"),
        "{:?}",
        second.resolved
    );
    // the facts: an opened page is not a delivered one
    let t = azlin_proto::watcher::read_tables(&c, due_at + 400)
        .await
        .unwrap();
    let f = azlin_proto::watcher::facts_from(
        &t,
        due_at + 400,
        azlin_proto::units::Secs::new(120),
        None,
    );
    assert_eq!(f.service.daily_report_at, None);
    // 07:11: a channel takes it
    azlin_proto::watcher::mark_sent(&c, &second.notices, due_at + 660)
        .await
        .unwrap();
    let t = azlin_proto::watcher::read_tables(&c, due_at + 700)
        .await
        .unwrap();
    let f = azlin_proto::watcher::facts_from(
        &t,
        due_at + 700,
        azlin_proto::units::Secs::new(120),
        None,
    );
    assert_eq!(f.service.daily_report_at, Some(due_at + 660));
    // 07:12: delivered, no longer wanted: it resolves, and nothing more is sent today
    let third = azlin_proto::watcher::run_once(&c, due_at + 720, None)
        .await
        .unwrap();
    assert_eq!(daily(&third.notices), 0, "{:?}", third.notices);
    assert!(
        third.resolved.iter().any(|k| k == "daily-report"),
        "{:?}",
        third.resolved
    );
}

/// X-AR6-f69c344c-4 through the run: a server registered ten minutes ago that has not reported yet (`server add`) is
/// on the status page the run publishes, as joining, and in no verdict: the block stays whole and no page opens for
/// it. Before, the exclusion of P2-14 sat in the view the page is made from, and the server was missing from `nodes`
/// for the hour.
#[tokio::test]
async fn x_ar6_f69c344c_4_a_joining_server_is_on_the_published_status_page_and_in_no_verdict() {
    let (_db, c) = control_db(&[1, 2]).await;
    for node in [1, 2] {
        c.execute(
            "insert into node_status(node_id, release, reported_at, ready, missing_pieces, failed_disks) values(?, 'v1', ?, 1, 0, '')",
            vec![Value::Integer(node), Value::Integer(NOW - 30)],
        )
        .await
        .unwrap();
    }
    c.execute(
        "insert into nodes(id, block_id, slot, name, sign_pubkey, box_pubkey, cluster_addr, public_url, created_at) values(3, 1, 2, 'n3', 'x', 'x', 'h:1', 'http://n', ?)",
        vec![Value::Integer(NOW - 600)],
    )
    .await
    .unwrap();
    let out = azlin_proto::watcher::run_once(&c, NOW, None).await.unwrap();
    let nodes = out.status["blocks"][0]["nodes"]
        .as_array()
        .expect("the page lists the block's nodes");
    assert_eq!(nodes.len(), 3, "{}", out.status);
    let new = nodes
        .iter()
        .find(|n| n["name"] == "n3")
        .expect("the new server is on the page");
    assert_eq!(new["joining"], true);
    assert_eq!(new["up"], false);
    assert_eq!(out.status["status"], "ok", "{}", out.status);
    let keys: Vec<String> = out.opened.iter().map(|a| a.key()).collect();
    assert!(
        !keys
            .iter()
            .any(|k| k == "block-down:b1" || k == "node-down:n3"),
        "a server that has had no hour yet pages nothing: {keys:?}"
    );
    assert!(out.problems.is_empty(), "{:?}", out.problems);
    // the Worker's `/status.json` route reads the same through `status_health` and `status_json`
    let health = azlin_proto::watcher::status_health(
        &c,
        azlin_proto::units::UnixSecs::<azlin_proto::units::WorkerClock>::new(NOW),
    )
    .await
    .unwrap();
    let page = azlin_proto::watcher::status_json(&health, NOW, azlin_proto::units::Secs::new(120));
    let listed = page["blocks"][0]["nodes"].as_array().expect("nodes");
    assert_eq!(listed.len(), 3, "{page}");
    assert!(
        listed
            .iter()
            .any(|n| n["name"] == "n3" && n["joining"] == true),
        "{page}"
    );
    assert_eq!(page["status"], "ok", "{page}");
}
