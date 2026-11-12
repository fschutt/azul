//! The watcher's whole run ([`run_once`]) over a scripted control database: what a rule that could
//! not read its table does to the page it already holds, and what the run says about it (REVIEW28
//! X-AR3-M1, X-AR3-ND1). The statements run through the real client and the real reader of every
//! table, so a rule that is wired in a function and not into the run does not pass here.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value as J};

use super::*;
use crate::alerts::Class;

const NOW: i64 = 1_791_590_400;

/// What a scripted database answers a statement with.
#[derive(Clone)]
enum Say {
    /// These columns and rows.
    Rows(Vec<&'static str>, Vec<Vec<J>>),
    /// SQLite's message for a table the database lacks.
    NoSuchTable(&'static str),
    /// The statement fails with this message (a locked database).
    Fails(&'static str),
}

fn int(v: i64) -> J {
    json!({"type": "integer", "value": v.to_string()})
}

fn text(v: &str) -> J {
    json!({"type": "text", "value": v})
}

fn null() -> J {
    json!({"type": "null"})
}

/// The count `n` as the statement of the late payments (and any count) answers it.
fn count(n: i64) -> Say {
    Say::Rows(vec!["n"], vec![vec![int(n)]])
}

/// The needle of the statement that counts the late payments nobody refunded.
const LATE: &str = "p.action in (";
/// The needle of the statement that reads the pages.
const PAGES: &str = "from pages";

/// An open page of `class` (`kind` is its key), as the `pages` table holds one.
fn open_page(id: i64, key: &str, class: Option<&str>) -> Vec<J> {
    vec![
        int(id),
        int(0),
        text(key),
        text("Azlin warning: x. Open AzCtl."),
        int(NOW - 3600),
        null(),
        int(1),
        class.map_or_else(null, text),
        null(),
        int(NOW - 3590),
        null(),
        null(),
    ]
}

const PAGE_COLS: [&str; 12] = [
    "id",
    "block_id",
    "kind",
    "message",
    "sent_at",
    "resolved_at",
    "delivered",
    "class",
    "node_id",
    "delivered_at",
    "resolved_sent_at",
    "clear_since",
];

/// A control database that answers the statements a script names, every count with 0 and every
/// other statement with no rows; it records what it was asked.
#[derive(Clone)]
struct Scripted {
    script: Vec<(&'static str, Say)>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Scripted {
    fn new(script: Vec<(&'static str, Say)>) -> Scripted {
        Scripted {
            script,
            seen: Arc::default(),
        }
    }

    /// The statements the run sent, in order.
    fn statements(&self) -> Vec<String> {
        self.seen.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn answer(&self, sql: &str) -> J {
        let said = self
            .script
            .iter()
            .find(|(needle, _)| sql.contains(needle))
            .map(|(_, say)| say.clone());
        let said = said.unwrap_or_else(|| {
            if sql.contains("count(*) as n") {
                count(0)
            } else {
                Say::Rows(vec![], vec![])
            }
        });
        match said {
            Say::Rows(cols, rows) => {
                let cols: Vec<J> = cols.iter().map(|c| json!({"name": c})).collect();
                json!({"type": "ok", "response": {"type": "execute", "result": {"cols": cols, "rows": rows}}})
            }
            Say::NoSuchTable(t) => {
                json!({"type": "error", "error": {"message": format!("no such table: {t}")}})
            }
            Say::Fails(why) => json!({"type": "error", "error": {"message": why}}),
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl HttpPost for Scripted {
    fn post_json<'a>(
        &'a self,
        _url: &'a str,
        _bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
    > {
        let v: J = serde_json::from_slice(&body).unwrap_or_default();
        let results: Vec<J> = v["requests"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|r| match r["stmt"]["sql"].as_str() {
                Some(sql) => {
                    if let Ok(mut seen) = self.seen.lock() {
                        seen.push(sql.to_string());
                    }
                    self.answer(sql)
                }
                None => json!({"type": "ok", "response": {"type": "close"}}),
            })
            .collect();
        let out = serde_json::to_vec(&json!({ "results": results })).unwrap_or_default();
        Box::pin(async move { Ok((200, out)) })
    }
}

/// One watcher run over `db` at [`NOW`].
fn run(db: &Scripted) -> Outcome {
    let client = Client::new(db.clone(), "http://turso.invalid", None);
    crate::hrana::ready(run_once(&client, NOW, None)).expect("the run is not an error")
}

fn keys(alerts: &[Alert]) -> Vec<String> {
    alerts.iter().map(Alert::key).collect()
}

/// X-AR3-M1: a payment that arrived after its checkout closed is booked for a refund and, before
/// this, paged nobody. The count the watcher reads opens `late-payment` through the run; no late
/// payment, no page; the statement that reads it is the shared one.
#[test]
fn x_ar3_m1_a_late_payment_opens_its_page_through_the_run() {
    let db = Scripted::new(vec![(LATE, count(2))]);
    let out = run(&db);
    assert_eq!(keys(&out.opened), vec!["late-payment".to_string()]);
    assert!(
        out.notices.iter().any(|n| n.class == Class::LatePayment),
        "the opening is a notice: {:?}",
        out.notices
    );
    assert!(out.problems.is_empty(), "{:?}", out.problems);
    assert!(
        db.statements()
            .iter()
            .any(|s| *s == crate::payment_events::unhandled_late_stmt().sql),
        "the run reads the shared statement"
    );
    let quiet = run(&Scripted::new(vec![(LATE, count(0))]));
    assert!(quiet.opened.is_empty(), "{:?}", quiet.opened);
}

/// X-AR3-M1: the page stays open while one late payment waits for its refund, and resolves once the
/// last is answered: the refund is the condition, never a clock (the page is a week old here).
#[test]
fn x_ar3_m1_the_page_stays_open_while_one_waits_and_resolves_when_the_last_is_answered() {
    let page = || {
        (
            PAGES,
            Say::Rows(
                PAGE_COLS.to_vec(),
                vec![open_page(7, "late-payment", Some("late-payment"))],
            ),
        )
    };
    // one is still unanswered, a week after the page opened
    let waiting = run(&Scripted::new(vec![(LATE, count(1)), page()]));
    assert!(waiting.resolved.is_empty(), "{:?}", waiting.resolved);
    assert_eq!(
        keys(&waiting.open),
        vec!["late-payment".to_string()],
        "the page stays open"
    );
    assert!(waiting.opened.is_empty(), "no second page for the same key");
    // the last one is answered: it resolves
    let answered = run(&Scripted::new(vec![(LATE, count(0)), page()]));
    assert_eq!(answered.resolved, vec!["late-payment".to_string()]);
}

/// X-AR3-M1: a payment table that cannot be read is a problem of the run - the dead-man switch
/// hears "failed" - and never "no late payments": the page that is open stays open, and no page opens
/// on a count nobody read. Both ways the count fails to read: the table is not there, and the answer
/// has no row (a count always has one).
#[test]
fn x_ar3_m1_an_unreadable_payment_table_is_a_problem_and_an_open_page_stays() {
    let page = (
        PAGES,
        Say::Rows(
            PAGE_COLS.to_vec(),
            vec![open_page(7, "late-payment", Some("late-payment"))],
        ),
    );
    for (what, say) in [
        ("no such table", Say::NoSuchTable("payment_events")),
        ("no row", Say::Rows(vec![], vec![])),
    ] {
        let out = run(&Scripted::new(vec![(LATE, say), page.clone()]));
        assert!(
            out.problems
                .iter()
                .any(|p| p.text.contains("payment_events")),
            "{what}: the run says it could not look: {:?}",
            out.problems
        );
        assert!(!out.healthy(0), "{what}: a rule could not look");
        assert!(
            out.resolved.is_empty(),
            "{what}: an unread count resolved the page: {:?}",
            out.resolved
        );
        assert_eq!(keys(&out.open), vec!["late-payment".to_string()], "{what}");
        assert!(out.opened.is_empty(), "{what}: {:?}", out.opened);
    }
    // with no page open an unread count opens none either
    let out = run(&Scripted::new(vec![(
        LATE,
        Say::NoSuchTable("payment_events"),
    )]));
    assert!(out.opened.is_empty(), "{:?}", out.opened);
    assert!(!out.problems.is_empty());
}

/// X-AR3-M1: what the run could not look at stays; what it read resolves as before. Another open page
/// whose condition is gone is resolved in the same run that left the late-payment page alone.
#[test]
fn x_ar3_m1_only_the_unread_class_is_left_alone() {
    let pages = (
        PAGES,
        Say::Rows(
            PAGE_COLS.to_vec(),
            vec![
                open_page(7, "late-payment", Some("late-payment")),
                open_page(8, "token-server-errors", Some("token-server-errors")),
            ],
        ),
    );
    let out = run(&Scripted::new(vec![
        (LATE, Say::NoSuchTable("payment_events")),
        pages,
    ]));
    assert_eq!(
        out.resolved,
        vec!["token-server-errors".to_string()],
        "a read class resolves"
    );
    assert_eq!(keys(&out.open), vec!["late-payment".to_string()]);
}

/// X-AR3-ND1: a Worker rolled back to a build that lacks a class a newer one opened. Its page of the
/// unknown class stays open however the run goes - it is no page from before the alerts - and the run says
/// so (the dead-man switch hears "failed"); the page from before the alerts, whose class is null, closes in
/// the same run. Through the run: the page rows are read, reconciled and written as the Worker does.
#[test]
fn x_ar3_nd1_a_rolled_back_watcher_leaves_a_page_of_a_newer_class_open_and_says_so() {
    let pages = (
        PAGES,
        Say::Rows(
            PAGE_COLS.to_vec(),
            vec![
                open_page(7, "zz-newer:n7", Some("zz-newer")),
                open_page(8, "block:b1:down", None),
            ],
        ),
    );
    let db = Scripted::new(vec![(LATE, count(0)), pages]);
    let out = run(&db);
    assert_eq!(
        out.resolved,
        vec!["block:b1:down".to_string()],
        "the page from before the alerts closes; the unknown one does not"
    );
    assert!(
        out.problems
            .iter()
            .any(|p| p.text.contains("zz-newer:n7") && p.text.contains("does not know")),
        "{:?}",
        out.problems
    );
    assert!(
        !out.healthy(0),
        "a page this build cannot judge is a problem"
    );
    let resolves = db
        .statements()
        .iter()
        .filter(|s| s.starts_with("update pages set resolved_at"))
        .count();
    assert_eq!(
        resolves,
        1,
        "one resolve ran, for the page from before the alerts: {:?}",
        db.statements()
    );
}

/// The rows of `alert_silences` as the statement reads them.
const SILENCE_COLS: [&str; 6] = ["id", "matchers", "starts_at", "ends_at", "reason", "author"];

/// X-AR3-ND4: a silence the watcher cannot read (a matcher label of a newer azctl, text that is no list)
/// silenced nothing and said nothing - the operator saw the silence in `azctl alert silence list` and the
/// page notified all the same. Each is a problem of the run now. The clean-up of `alert_silences` still
/// runs (the TABLE read; one row did not decode), and it is left out only when the table is the one that
/// did not read - decided by the problem's table, not by a search of its words.
#[test]
fn x_ar3_nd4_an_unreadable_silence_is_a_problem_and_only_a_missing_table_skips_the_clean_up() {
    let rows = Say::Rows(
        SILENCE_COLS.to_vec(),
        vec![
            vec![
                int(5),
                text("not json"),
                int(NOW - 60),
                int(NOW + 3600),
                text("x"),
                text("y"),
            ],
            vec![
                int(6),
                text(r#"["no-such-label=3"]"#),
                int(NOW - 60),
                int(NOW + 3600),
                text("x"),
                text("y"),
            ],
        ],
    );
    let db = Scripted::new(vec![("select id, matchers", rows)]);
    let out = run(&db);
    for id in [5, 6] {
        assert!(
            out.problems
                .iter()
                .any(|p| p.text.contains(&format!("silence {id} cannot be read"))),
            "silence {id}: {:?}",
            out.problems
        );
    }
    assert!(
        out.problems.iter().all(|p| p.table.is_none()),
        "a row that does not decode is no table's failure: {:?}",
        out.problems
    );
    assert!(
        db.statements()
            .iter()
            .any(|s| s.starts_with("delete from alert_silences")),
        "the clean-up ran: the table was read"
    );
    // the table is missing: its own problem says so, and the clean-up that would fail the same way is left out
    let missing = Scripted::new(vec![(
        "select id, matchers",
        Say::NoSuchTable("alert_silences"),
    )]);
    let out = run(&missing);
    assert!(
        out.problems
            .iter()
            .any(|p| p.table == Some("alert_silences")),
        "{:?}",
        out.problems
    );
    assert!(
        !missing
            .statements()
            .iter()
            .any(|s| s.starts_with("delete from alert_silences")),
        "{:?}",
        missing.statements()
    );
}

/// X-AR3-ND4: a mute of a class this build does not know is a problem of the run, not a skipped row.
#[test]
fn x_ar3_nd4_a_mute_of_a_class_this_build_does_not_know_is_a_problem() {
    let rows = Say::Rows(
        vec!["class", "node_id", "block_id", "until"],
        vec![
            vec![text("node-down"), int(7), null(), int(NOW + 3600)],
            vec![
                text("a-class-of-a-newer-watcher"),
                null(),
                null(),
                int(NOW + 3600),
            ],
        ],
    );
    let out = run(&Scripted::new(vec![("select class, node_id", rows)]));
    let said: Vec<&str> = out
        .problems
        .iter()
        .map(|p| p.text.as_str())
        .filter(|t| t.contains("a mute cannot be read here"))
        .collect();
    assert_eq!(said.len(), 1, "{:?}", out.problems);
    assert!(said[0].contains("a-class-of-a-newer-watcher"), "{said:?}");
}

/// X-AR3-ND5: three `?` sit between the page rows being written and the notices being returned; the run's
/// problems died with the `Err`. A run that fails keeps what it had noted: here the payment table is
/// missing (a problem) and the insert of the page that opens fails on a locked database.
#[test]
fn x_ar3_nd5_a_run_that_fails_keeps_the_problems_it_had_noted() {
    let db = Scripted::new(vec![
        (LATE, Say::NoSuchTable("payment_events")),
        ("node_id = 0 and level = 'error'", count(3)),
        ("insert into pages", Say::Fails("database is locked")),
    ]);
    let client = Client::new(db.clone(), "http://turso.invalid", None);
    let err = crate::hrana::ready(run_once(&client, NOW, None))
        .expect_err("the page cannot be written: the run fails");
    assert!(
        err.problems
            .iter()
            .any(|p| p.table == Some("payment_events")),
        "the problem noted before the failure is on the error: {:?}",
        err.problems
    );
    let said = err.to_string();
    assert!(
        said.contains("database is locked") && said.contains("payment_events"),
        "the hosts print the error: {said}"
    );
}

/// X-AR3-ND2: a count nobody read is not 0. Each count a page stands on - the token server's errors, the
/// unknown certificates, the open reversals, the late payments - answers one row whenever its table reads;
/// none is a problem of the run, and the page that is open stays open (it was resolved by a 0 nobody read).
#[test]
fn x_ar3_nd2_an_unread_count_is_never_zero_and_never_resolves_its_page() {
    let counts: [(&str, &str, &str); 4] = [
        (
            "token-server-errors",
            "node_id = 0 and level = 'error'",
            "node_events",
        ),
        ("cert-unknown", "from ct_certs where known = 0", "ct_certs"),
        (
            "payment-reversal",
            "kind in ('sepa_return', 'chargeback')",
            "payment_events",
        ),
        ("late-payment", LATE, "payment_events"),
    ];
    for (class, needle, table) in counts {
        let page = (
            PAGES,
            Say::Rows(PAGE_COLS.to_vec(), vec![open_page(7, class, Some(class))]),
        );
        let out = run(&Scripted::new(vec![
            (needle, Say::Rows(vec![], vec![])),
            page.clone(),
        ]));
        assert!(
            out.problems.iter().any(|p| p.table == Some(table)),
            "{class}: the count that answered no row is a problem of {table}: {:?}",
            out.problems
        );
        assert!(
            out.resolved.is_empty(),
            "{class}: an unread count resolved its page: {:?}",
            out.resolved
        );
        // and a count that read 0 resolves it, as before
        let read = run(&Scripted::new(vec![(needle, count(0)), page]));
        assert_eq!(read.resolved, vec![class.to_string()], "{class}");
    }
}
