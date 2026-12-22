//! D5 (ARCH29 9.10.10): a second writer appears - a second AzCtl, an old token server. Must hold: it is
//! refused; one writer per database is ENFORCED, not assumed (`planning/architecture.md` 4.1: "every
//! database has one writer", "no node ever holds a token that writes operator or payment data").
//!
//! Two layers keep it, and today only the first is partly in place:
//!
//! 1. the TOKEN: a database's token is read-only or read-write for the whole database, and only that
//!    database's key signs it (4.1 "Tokens are scoped to one database"; sqld and Turso agree, pinned by
//!    `ctl/sqld_proof_tests.rs`). What a token may do per TABLE is the part nobody has seen enforced
//!    (X-DELTA-ARCH31-1: sqld ignores a node token's per-table claim, 77 statements went through; C04 is the
//!    owner's run on Turso Cloud), so the property is written here and stays `#[ignore]` until the split
//!    gives a node no token that reaches the other databases at all;
//! 2. the SIGNED ROW: a reader acts on an operator row only when the operator's key signed it (4.1 "operator
//!    rows that take access away are signed too", rowsig), so a writer that holds a valid token and the wrong
//!    key changes nothing a node acts on. This is what makes "one writer" real in the `ctl` database today.

use azlin_proto::authority::{Role, Verb, TABLES};
use azlin_proto::master::MasterKey;
use azlin_proto::rowsig;
use serde_json::{json, Value as Json};

use super::*;

/// The statements that try to change `table` with `verb`, and change nothing even when they are let
/// through (`where 1 = 0`): one per verb, built from the table's own first column. `None` when the table
/// is not in the database.
async fn probes(admin: &ControlClient, table: &str) -> Option<Vec<(Verb, &'static str, String)>> {
    let cols = admin
        .query(
            &format!("select name from pragma_table_info('{table}') order by cid limit 1"),
            vec![],
        )
        .await
        .ok()?;
    let first = cols.first()?.text("name").ok()?;
    Some(vec![
        (
            Verb::DELETE,
            "delete",
            format!("delete from \"{table}\" where 1 = 0"),
        ),
        (
            Verb::ADD,
            "insert",
            format!("insert into \"{table}\" select * from \"{table}\" where 1 = 0"),
        ),
        (
            Verb::UPDATE,
            "update",
            format!("update \"{table}\" set \"{first}\" = \"{first}\" where 1 = 0"),
        ),
    ])
}

/// What a node's token is let do that the matrix denies it: how many writes were tried, and the writes that
/// went through (`delete <table>`). Every probe is run with AzCtl's own token first: a statement the
/// database refuses AzCtl too says nothing about the node's token and is not counted. `model`: the
/// database enforces a token's per-table claim, as the owner supposes Turso Cloud does (C04); off, it
/// answers as sqld does, which reads no such claim (X-DELTA-ARCH31-1).
async fn writes_let_through(model: bool) -> (usize, Vec<String>) {
    let t = Turso::start(1, model).await;
    let admin = t.ctl();
    admin.apply_schema().await.expect("the schema");
    let node = t.client(Some(t.node_token("n1")));
    let (mut probed, mut through) = (0usize, Vec::new());
    for table in TABLES {
        let held = table.verbs(Role::Node);
        let Some(list) = probes(&admin.client, table.name).await else {
            continue;
        };
        for (verb, word, sql) in list {
            if held.has(verb) || admin.client.execute(&sql, vec![]).await.is_err() {
                continue;
            }
            probed += 1;
            if node.execute(&sql, vec![]).await.is_ok() {
                through.push(format!("{word} {}", table.name));
            }
        }
    }
    (probed, through)
}

/// D5, the property: a node's token is refused a write to every table the matrix gives nodes no verb on
/// (`authority::TABLES`, 4.1 "Tokens": a node holds `ctl` read-only and writes only its own signed rows of
/// `fleet`, `tele`, `bulk`). RED BY DESIGN today: the database the nodes get is one, a node token is a
/// whole-database read-write token whose per-table claim sqld does not read (X-DELTA-ARCH31-1), and every
/// statement below is let through. It runs under `--ignored` and its failure message is the evidence; it
/// turns green when the writers are split into databases and the node holds no token that writes the
/// others (the push join, S12).
#[test]
#[ignore = "X-DELTA-ARCH31-1"]
fn d5_a_node_token_is_refused_a_write_to_every_table_the_matrix_gives_nodes_no_verb_on() {
    world(|_master| async move {
        let (probed, through) = writes_let_through(false).await;
        assert!(
            probed > 100,
            "the probe is not vacuous: {probed} writes the matrix denies a node were tried"
        );
        assert!(
            through.is_empty(),
            "{} of {probed} writes the matrix gives a node no verb for were let through, first: {:?}",
            through.len(),
            &through[..through.len().min(8)]
        );
    });
}

/// D5, the negative control of the test above: the same probes against a database that DOES enforce a
/// token's per-table claim (the Turso model, `Standin::turso_model`) are refused, every one - so the red
/// of the property is the database's, not a probe that fails for another reason. This proves the model and
/// the probes, never the provider: the owner's run on Turso Cloud (C04) is the input that does.
#[test]
fn d5_the_same_probes_are_all_refused_by_a_database_that_enforces_the_nodes_claim() {
    world(|_master| async move {
        let (probed, through) = writes_let_through(true).await;
        assert!(
            probed > 100,
            "{probed} writes the matrix denies a node were tried"
        );
        assert!(through.is_empty(), "the model let through: {through:?}");
    });
}

/// One pipeline of `requests` as `token` sends it: the status and the body.
fn send(db: &Standin, token: Option<&str>, requests: &[Json]) -> (u16, Json) {
    let body = json!({ "baton": null, "requests": requests }).to_string();
    let auth = token.map(|t| format!("Bearer {t}"));
    let r = db.handle("POST", "/v2/pipeline", auth.as_deref(), body.as_bytes());
    (
        r.status,
        serde_json::from_slice(&r.body).unwrap_or(Json::Null),
    )
}

fn execute(sql: &str) -> Json {
    json!({"type": "execute", "stmt": {"sql": sql, "args": []}})
}

fn batch(sqls: &[&str]) -> Json {
    let steps: Vec<Json> = sqls
        .iter()
        .map(|s| json!({"stmt": {"sql": s, "args": []}}))
        .collect();
    json!({"type": "batch", "batch": {"steps": steps}})
}

/// Every kind of write a second writer may try, on one table AzCtl owns (`node_config`).
const WRITES: &[&str] = &[
    "insert into node_config(key, value, version, sig) values('d5', 'x', 1, 'x')",
    "update node_config set value = 'y'",
    "delete from node_config",
    "insert or replace into node_config(key, value, version, sig) values('d5', 'x', 1, 'x')",
    "insert into node_config(key, value, version, sig) values('d5', 'x', 1, 'x') on conflict(key) do update set value = 'z'",
    "with s as (select 'd5' as k) insert into node_config(key, value, version, sig) select k, 'x', 1, 'x' from s",
    "create table d5_new(x)",
    "alter table node_config add column d5_col text",
    "drop table node_config",
    "pragma user_version = 7",
];

/// D5, what IS enforced today (4.1 "Tokens"; the whole-database claim, the only one sqld and Turso both
/// read): a token that may not write (`"a": "ro"`, the `ctl` token every node is to hold) is refused every
/// kind of write, alone, among reads, inside a batch and as a script, the WHOLE pipeline with HTTP 403 and
/// nothing of it run - the reads beside the write are not answered either, and the database is as it was.
#[test]
fn d5_a_read_only_token_is_refused_every_kind_of_write_whole_and_the_database_is_unchanged() {
    world(|_master| async move {
        let t = Turso::start(1, false).await;
        t.ctl().apply_schema().await.expect("the schema");
        let (ro, rw) = (t.token("ro", "second"), t.token("rw", "ctl"));
        let db = t.standin();
        let before = send(
            &db,
            Some(&rw),
            &[execute("select (select count(*) from node_config) as n, (select user_version from pragma_user_version) as v, (select count(*) from sqlite_master) as tables_and_columns")],
        );
        for sql in WRITES {
            let shapes: [(&str, Vec<Json>); 4] = [
                ("alone", vec![execute(sql)]),
                (
                    "among reads",
                    vec![execute("select 1"), execute(sql), execute("select 2")],
                ),
                ("in a batch", vec![batch(&["select 1", sql, "select 2"])]),
                (
                    "as a script",
                    vec![json!({"type": "sequence", "sql": format!("{sql};")})],
                ),
            ];
            for (how, requests) in shapes {
                let (status, answer) = send(&db, Some(&ro), &requests);
                assert_eq!(status, 403, "{sql} {how}: {answer}");
                assert!(
                    answer.get("results").is_none(),
                    "{sql} {how}: the refusal runs and answers nothing of the pipeline: {answer}"
                );
            }
        }
        let after = send(
            &db,
            Some(&rw),
            &[execute("select (select count(*) from node_config) as n, (select user_version from pragma_user_version) as v, (select count(*) from sqlite_master) as tables_and_columns")],
        );
        assert_eq!(before, after, "no refused write changed the database");
        // and a read is answered
        let (status, answer) = send(&db, Some(&ro), &[execute("select 1 as one")]);
        assert_eq!((status, answer.get("results").is_some()), (200, true));
    });
}

/// D5, tokens are scoped to one database (4.1: "never a group token"; the eight databases are eight keys):
/// a token signed by another database's key, a token with no key at all, an expired one, and every token of
/// a database whose tokens were rotated are refused with 401, for a read as for a write. The second writer
/// that holds a token of `fleet` writes nothing into `ctl`.
#[test]
fn d5_a_token_of_another_database_an_expired_one_and_a_rotated_one_are_refused() {
    world(|_master| async move {
        let ctl_db = Turso::start(1, false).await;
        let fleet_db = Turso::start(2, false).await;
        let read = [execute("select 1")];
        let write = [execute("create table d5_x(x)")];
        let strangers = [
            (
                "a token of another database",
                Some(fleet_db.token("rw", "n1")),
            ),
            ("no token", None),
            (
                "an expired token",
                Some(
                    crate::ctl::control::mint_jwt(
                        &azlin_proto::keys::Seed([1; 32]),
                        "rw",
                        azinit::util::now() - 3600,
                        Some("old"),
                    )
                    .expect("a token"),
                ),
            ),
        ];
        for (who, token) in &strangers {
            for (what, requests) in [("read", &read), ("write", &write)] {
                let (status, _) = send(&ctl_db.standin(), token.as_deref(), requests);
                assert_eq!(status, 401, "{who} {what}");
            }
        }
        // the database's own token is taken ...
        let own = ctl_db.token("rw", "ctl");
        assert_eq!(send(&ctl_db.standin(), Some(&own), &read).0, 200);
        // ... until Turso invalidates the database's tokens: the old one is a 401, the new one is taken
        let new_seed = ctl_db.rotate();
        for (what, requests) in [("read", &read), ("write", &write)] {
            let (status, _) = send(&ctl_db.standin(), Some(&own), requests);
            assert_eq!(
                status, 401,
                "a rotated database refuses the old token's {what}"
            );
        }
        let fresh =
            crate::ctl::control::mint_jwt(&new_seed, "rw", azinit::util::now() + 3600, Some("ctl"))
                .expect("a token");
        assert_eq!(send(&ctl_db.standin(), Some(&fresh), &read).0, 200);
    });
}

/// D5, the signed row (4.1: operator rows are signed with the operator key, nodes ignore the others): a
/// second writer that holds a VALID token of the `ctl` database - the token is no barrier - and another
/// token master writes `node_config` rows, one of its own and one over the real writer's row; a node takes
/// neither. The real writer's row, signed by the generation the node trusts, is taken.
#[test]
fn d5_a_second_writer_with_a_valid_token_writes_rows_no_node_acts_on() {
    world(|master| async move {
        let t = Turso::start(1, false).await;
        let c = Cluster::make(&t, &master).await;
        let node = c.node(&t, None);
        let at = azinit::util::now();
        for (key, value) in [("d5_own", "own"), ("d5_over", "own")] {
            rowsig::set_config(&c.ctl.client, &master, key, value, at)
                .await
                .expect("the real writer's row");
        }
        // a second AzCtl: the same database, a token that writes everything, another token master
        let other = MasterKey::new(0, [9; 32]);
        let second = t.ctl();
        for (key, value) in [("d5_second", "second"), ("d5_over", "second")] {
            rowsig::set_config(&second.client, &other, key, value, at + 10)
                .await
                .expect("the second writer is let write: its token is a valid one");
        }
        node.poll_once().await.expect("a poll");
        let st = node.get();
        assert_eq!(
            st.config("d5_own"),
            Some("own"),
            "the real writer's row counts"
        );
        assert_eq!(
            st.config("d5_second"),
            None,
            "a row of the second writer's own"
        );
        assert_ne!(
            st.config("d5_over"),
            Some("second"),
            "the second writer's value over the real one"
        );
    });
}
