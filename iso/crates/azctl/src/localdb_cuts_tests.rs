//! The stand-in's cut plan (ARCH28 RF16, AR1-8): the request a test numbers is failed as a
//! database fails it, applied with its answer lost, or never delivered; the others are answered.
//! Tested on the requests the Hrana client sends: independent statements in one pipeline
//! (`execute_many`) and a transaction (`Client::transaction`, a batch), straight into the
//! stand-in's handler and once over a real socket.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value as Json};

use super::*;

fn pipeline_body(requests: Json) -> Vec<u8> {
    json!({"baton": null, "requests": requests})
        .to_string()
        .into_bytes()
}

/// The pipeline `Client::execute_many` sends: each statement as an `execute`, then `close`.
fn independent(sqls: &[&str]) -> Vec<u8> {
    let mut requests: Vec<Json> = sqls
        .iter()
        .map(|s| json!({"type": "execute", "stmt": {"sql": s, "args": []}}))
        .collect();
    requests.push(json!({"type": "close"}));
    pipeline_body(Json::Array(requests))
}

/// The pipeline `Client::transaction` sends: `BEGIN IMMEDIATE`, each statement when the one
/// before went through, `COMMIT` when the last did, else `ROLLBACK`; then `close`.
fn transaction(sqls: &[&str]) -> Vec<u8> {
    let n = sqls.len();
    let mut steps = vec![json!({"stmt": {"sql": "BEGIN IMMEDIATE", "args": []}})];
    for (i, s) in sqls.iter().enumerate() {
        steps.push(json!({"condition": {"type": "ok", "step": i}, "stmt": {"sql": s, "args": []}}));
    }
    steps.push(
        json!({"condition": {"type": "ok", "step": n}, "stmt": {"sql": "COMMIT", "args": []}}),
    );
    steps.push(json!({"condition": {"type": "not", "cond": {"type": "ok", "step": n + 1}}, "stmt": {"sql": "ROLLBACK", "args": []}}));
    pipeline_body(json!([{"type": "batch", "batch": {"steps": steps}}, {"type": "close"}]))
}

/// A stand-in with the table `t(a)`, and a plan that cuts nothing yet.
fn with_table() -> (Standin, Arc<CutPlan>) {
    let db = Standin::open(None, None).unwrap();
    let made = db.handle(
        "POST",
        "/v2/pipeline",
        None,
        &independent(&["create table t(a text primary key)"]),
    );
    assert_eq!(made.status, 200);
    (db, CutPlan::new())
}

/// The rows of `t`, read past the plan (a read is not a request of the operation).
fn rows(db: &Standin) -> i64 {
    let r = db.handle(
        "POST",
        "/v2/pipeline",
        None,
        &independent(&["select count(*) as n from t"]),
    );
    let v: Json = serde_json::from_slice(&r.body).unwrap();
    v["results"][0]["response"]["result"]["rows"][0][0]["value"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

fn answered(a: Answer) -> Json {
    match a {
        Answer::Reply(r) => {
            assert_eq!(r.status, 200);
            serde_json::from_slice(&r.body).unwrap()
        }
        Answer::Hangup => panic!("the connection was cut"),
    }
}

/// RF16: the database fails the last statement of a pipeline of independent statements, as a
/// failing database does: the statements before it stay written (the half-written pair a cut
/// matrix looks for), the last did not run, and the answer says so.
#[test]
fn rf16_a_failed_pipeline_keeps_the_statements_before_its_last_and_fails_the_last() {
    let (db, plan) = with_table();
    plan.cut_request(1, Cut::Fail);
    let body = independent(&["insert into t values('a')", "insert into t values('b')"]);
    let v = answered(db.handle_planned(&plan, "POST", "/v2/pipeline", None, &body));
    assert_eq!(
        v["results"][0]["type"], "ok",
        "the first statement ran: {v}"
    );
    assert_eq!(v["results"][1]["type"], "error", "the last one failed: {v}");
    assert_eq!(v["results"][1]["error"]["code"], "SQLITE_IOERR");
    assert_eq!(v["results"][2]["type"], "ok", "the close: {v}");
    assert_eq!(rows(&db), 1, "'a' stays written and 'b' did not run");
    assert_eq!(plan.fired(), vec![Cut::Fail]);
}

/// RF16: the same failure inside a transaction rolls it back whole - neither insert stays - and
/// the batch's answer is the Hrana client's: the failed statement's error, the COMMIT skipped,
/// the ROLLBACK run.
#[test]
fn rf16_a_failed_transaction_is_rolled_back_whole() {
    let (db, plan) = with_table();
    plan.cut_request(1, Cut::Fail);
    let body = transaction(&["insert into t values('a')", "insert into t values('b')"]);
    let v = answered(db.handle_planned(&plan, "POST", "/v2/pipeline", None, &body));
    let result = &v["results"][0]["response"]["result"];
    // 0 BEGIN, 1 insert a, 2 insert b (the last before COMMIT, failed), 3 COMMIT, 4 ROLLBACK
    assert!(
        result["step_errors"][2]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("disk I/O error"),
        "{result}"
    );
    assert!(!result["step_results"][1].is_null(), "'a' ran inside it");
    assert!(
        result["step_results"][3].is_null(),
        "the COMMIT did not run"
    );
    assert!(!result["step_results"][4].is_null(), "the ROLLBACK ran");
    assert_eq!(rows(&db), 0, "neither insert survives");
}

/// RF16: an answer that is lost was applied; a request that never arrives was not. Both leave
/// the caller with nothing to read, and the next request is answered again.
#[test]
fn rf16_a_lost_answer_was_applied_and_a_dropped_request_was_not() {
    let (db, plan) = with_table();
    let send =
        |sql: &str| db.handle_planned(&plan, "POST", "/v2/pipeline", None, &independent(&[sql]));
    plan.cut_request(1, Cut::Lose);
    assert_eq!(send("insert into t values('a')"), Answer::Hangup);
    assert_eq!(rows(&db), 1, "the lost answer's request ran");
    plan.cut_request(1, Cut::Drop);
    assert_eq!(send("insert into t values('b')"), Answer::Hangup);
    assert_eq!(
        rows(&db),
        1,
        "the dropped request never reached the database"
    );
    assert!(matches!(send("insert into t values('c')"), Answer::Reply(r) if r.status == 200));
    assert_eq!(rows(&db), 2);
    assert_eq!(plan.fired(), vec![Cut::Lose, Cut::Drop]);
}

/// RF16: only a pipeline is a request of an operation (the probes are not numbered), the cut is
/// the n-th request from now, and it fires once.
#[test]
fn rf16_only_pipelines_are_numbered_and_the_cut_is_the_nth_from_now_and_fires_once() {
    let (db, plan) = with_table();
    for (method, path) in [("GET", "/health"), ("GET", "/v2"), ("GET", "/version")] {
        let a = db.handle_planned(&plan, method, path, None, b"");
        assert!(matches!(a, Answer::Reply(_)), "{method} {path}");
    }
    assert_eq!(plan.requests(), 0, "a probe is no request of an operation");
    let send =
        |sql: &str| db.handle_planned(&plan, "POST", "/v2/pipeline", None, &independent(&[sql]));
    assert!(matches!(send("select 1"), Answer::Reply(_)));
    assert!(matches!(send("select 2"), Answer::Reply(_)));
    assert_eq!(plan.requests(), 2);
    // the 2nd request from now is the 4th since the plan was made
    plan.cut_request(2, Cut::Drop);
    assert!(matches!(send("select 3"), Answer::Reply(_)));
    assert_eq!(send("select 4"), Answer::Hangup);
    assert!(
        matches!(send("select 5"), Answer::Reply(_)),
        "a cut fires once"
    );
    assert_eq!(plan.requests(), 5);
    assert_eq!(plan.fired(), vec![Cut::Drop]);
}

/// RF16 over a real socket: a lost answer and a dropped request close the connection with
/// nothing sent - the caller reads an error, not a status - and the connection after them is
/// served again.
#[tokio::test]
async fn rf16_a_cut_over_a_real_socket_closes_the_connection_without_an_answer() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let db = Arc::new(Standin::open(None, None).unwrap());
    let plan = CutPlan::new();
    tokio::spawn(serve_cuts(listener, db.clone(), plan.clone()));
    let http = crate::ctl::http::client(Duration::from_secs(20)).unwrap();
    let post = |body: Vec<u8>| {
        let http = http.clone();
        async move {
            http.post(format!("http://{addr}/v2/pipeline"))
                .body(body)
                .send()
                .await
        }
    };
    let made = post(independent(&["create table t(a text primary key)"]))
        .await
        .unwrap();
    assert_eq!(made.status(), 200);

    plan.cut_request(1, Cut::Lose);
    let lost = post(independent(&["insert into t values('a')"])).await;
    assert!(lost.is_err(), "no answer to a lost one: {lost:?}");
    assert_eq!(rows(&db), 1, "and it was applied");

    plan.cut_request(1, Cut::Drop);
    let dropped = post(independent(&["insert into t values('b')"])).await;
    assert!(dropped.is_err(), "no answer to a dropped one: {dropped:?}");
    assert_eq!(rows(&db), 1, "and it was not");

    let after = post(independent(&["insert into t values('c')"]))
        .await
        .unwrap();
    assert_eq!(after.status(), 200, "the next request is answered");
    assert_eq!(rows(&db), 2);
    assert_eq!(plan.fired(), vec![Cut::Lose, Cut::Drop]);
}
