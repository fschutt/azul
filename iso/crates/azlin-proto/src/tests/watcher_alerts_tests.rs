//! The watcher's whole run ([`run_once`]) over a scripted control database: what a rule that could
//! not read its table does to the page it already holds, and what the run says about it (REVIEW28
//! X-AR3-M1, X-AR3-ND1). The statements run through the real client and the real reader of every
//! table, so a rule that is wired in a function and not into the run does not pass here.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value as J};

use super::*;
use crate::alerts::{Class, Severity};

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
/// so; the page from before the alerts, whose class is null, closes in the same run. The page row stores its
/// words, so the page is TOLD by them and the problem is a note, no `/fail` (X-DELTA-NODE6-8). Through the run:
/// the page rows are read, reconciled and written as the Worker does.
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
    let said = out
        .problems
        .iter()
        .find(|p| p.text.contains("zz-newer:n7"))
        .expect("the run says it");
    assert_eq!(
        said.kind,
        alerts::ProblemKind::Note,
        "its words are stored: it is told by them, and no rule was blind"
    );
    assert!(out.healthy(out.notices.len()), "{:?}", out.problems);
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

const DAY: i64 = 86_400;

/// The scripted answers of one block of 2+1 with its three nodes. A node of `silent` has no heartbeat
/// row (registered a month ago, so the watcher counts it down); the others report a clean heartbeat of
/// ten seconds ago. Node 2's missing-pieces cell is `missing2` and its list of failed disks `failed2`:
/// a number and an empty text are what a node of this release writes, none what a release before the
/// field leaves.
fn cluster(silent: &[i64], missing2: J, failed2: J) -> Vec<(&'static str, Say)> {
    let node = |id: i64| {
        vec![
            int(id),
            int(1),
            int(id - 1),
            text(&format!("n{id}")),
            int(NOW - 30 * DAY),
        ]
    };
    let beat = |id: i64| {
        let (missing, failed) = if id == 2 {
            (missing2.clone(), failed2.clone())
        } else {
            (int(0), text(""))
        };
        vec![int(id), int(NOW - 10), int(1), missing, failed, int(NOW)]
    };
    vec![
        (
            "from blocks order by id",
            Say::Rows(
                vec![
                    "id",
                    "name",
                    "endpoint",
                    "box_pubkey",
                    "k",
                    "m",
                    "created_at",
                ],
                vec![vec![
                    int(1),
                    text("b1"),
                    text("https://b1.example"),
                    text("pk"),
                    int(2),
                    int(1),
                    int(NOW - 90 * DAY),
                ]],
            ),
        ),
        (
            "from nodes order by block_id",
            Say::Rows(
                vec!["id", "block_id", "slot", "name", "created_at"],
                (1..=3).map(node).collect(),
            ),
        ),
        (
            "as db_now from node_status",
            Say::Rows(
                vec![
                    "node_id",
                    "reported_at",
                    "ready",
                    "missing_pieces",
                    "failed_disks",
                    "db_now",
                ],
                (1..=3)
                    .filter(|id| !silent.contains(id))
                    .map(beat)
                    .collect(),
            ),
        ),
    ]
}

/// The newest boot of node 1: an update that started two hours ago and never served (`s3d-started`,
/// `pending:`), the way a node that hangs while booting leaves its row. No node signs a boot row yet, so
/// nothing vouches for it.
fn stuck_boot() -> (&'static str, Say) {
    (
        "from node_boot b join",
        Say::Rows(
            vec![
                "node_id",
                "boot_id",
                "started_at",
                "updated_at",
                "phase",
                "release",
                "upgrade",
                "clock_ok",
                "dropped",
            ],
            vec![vec![
                int(1),
                text("boot-1"),
                int(NOW - 2 * 3600),
                int(NOW - 2 * 3600 + 60),
                text("s3d-started"),
                text("v2.0.0"),
                text(&crate::upgrade_mark::UpgradeMark::Pending("v2.0.0".into()).to_string()),
                int(1),
                int(0),
            ]],
        ),
    )
}

/// X-DELTA-NODE6-1 (MAJOR): a node that dies while booting is the commonest way a node goes silent. It is a
/// PAGE (`node-down`, once, beside the boot's own page) and no `/fail`: healthchecks.io puts a check down
/// on its first `/fail` and notifies on that change of state only, so a `/fail` that stood for as long as
/// the node stays dead could not be told from a watcher that died. The run still SAYS that it ignored the
/// unsigned row (a note for `azctl watch` and the Worker's log). Through the run and `Outcome::healthy`,
/// the function both hosts ping by: the old rule (`problems.is_empty()`) made this run a `/fail`.
#[test]
fn x_delta_node6_1_a_silent_node_with_an_unsigned_stuck_boot_is_one_page_and_no_fail() {
    let mut script = cluster(&[1], int(0), text(""));
    script.push(stuck_boot());
    let out = run(&Scripted::new(script));
    let opened = keys(&out.opened);
    assert_eq!(
        opened.iter().filter(|k| k.starts_with("node-down")).count(),
        1,
        "the silent node is paged, once: {opened:?}"
    );
    assert!(
        opened.contains(&"upgrade-stuck:n1".to_string()),
        "beside the page the boot's own row opens: {opened:?}"
    );
    let said: Vec<&Problem> = out
        .problems
        .iter()
        .filter(|p| p.text.contains("unsigned boot row ignored for node 1"))
        .collect();
    assert_eq!(said.len(), 1, "the run says it: {:?}", out.problems);
    assert_eq!(said[0].kind, alerts::ProblemKind::Note);
    assert!(
        out.problems.iter().all(|p| !p.is_blind()),
        "nothing in this run is blind: {:?}",
        out.problems
    );
    assert!(
        out.healthy(out.notices.len()),
        "a dead node is a page and not a /fail: {:?}",
        out.problems
    );
    // a notice no channel took is still a `/fail`: the pages cannot reach the operator
    assert!(!out.notices.is_empty());
    assert!(!out.healthy(0), "a due notice that went out nowhere");
}

/// X-DELTA-NODE6-1: a node that reports and sends no count of its missing pieces (a release before the
/// field), one that could not read it, and one without a list of failed disks are states of a working
/// cluster that last for as long as the node runs that release: each is a note the run says and no
/// `/fail`.
#[test]
fn x_delta_node6_1_a_reporting_node_without_its_counts_is_a_note_and_no_fail() {
    for (what, missing, failed, said) in [
        (
            "no missing-pieces count",
            null(),
            text(""),
            "node 2: it reports no missing-pieces count",
        ),
        (
            "a count the node could not read",
            int(-1),
            text(""),
            "node 2: it could not read its missing pieces",
        ),
        (
            "no list of failed disks",
            int(0),
            null(),
            "node 2: it reports no list of failed disks",
        ),
    ] {
        let out = run(&Scripted::new(cluster(&[], missing, failed)));
        let notes: Vec<&Problem> = out
            .problems
            .iter()
            .filter(|p| p.text.contains(said))
            .collect();
        assert_eq!(notes.len(), 1, "{what}: {:?}", out.problems);
        assert_eq!(notes[0].kind, alerts::ProblemKind::Note, "{what}");
        assert!(
            out.healthy(out.notices.len()),
            "{what}: a node on an older release is no reason for /fail: {:?}",
            out.problems
        );
    }
    // the control: a node that reports everything says nothing at all
    let clean = run(&Scripted::new(cluster(&[], int(0), text(""))));
    assert!(clean.problems.is_empty(), "{:?}", clean.problems);
    assert!(clean.healthy(clean.notices.len()));
}

/// X-DELTA-NODE6-1, the other half: what the watcher could not LOOK at stays a `/fail`, notes beside it
/// or not. A missing payment table (and a count that answered no row, and a table of the other reads),
/// the watcher's own bookkeeping that did not write. The control of the test above: a fix that made every problem a
/// note would pass that one and fail this.
#[test]
fn x_delta_node6_1_what_the_run_could_not_look_at_is_blind_and_a_fail_beside_the_notes() {
    // a note (the unsigned stuck boot of a silent node) and a table the rules read that is not there
    let mut script = cluster(&[1], int(0), text(""));
    script.push(stuck_boot());
    script.push((LATE, Say::NoSuchTable("payment_events")));
    let out = run(&Scripted::new(script));
    assert!(
        out.problems
            .iter()
            .any(|p| p.is_blind() && p.table == Some("payment_events")),
        "{:?}",
        out.problems
    );
    assert!(out.problems.iter().any(|p| !p.is_blind()), "the note stays");
    assert!(
        !out.healthy(out.notices.len()),
        "every notice went out, but a rule could not look"
    );
    // a count that answered no row is blind too
    let mut script = cluster(&[], int(0), text(""));
    script.push((LATE, Say::Rows(vec![], vec![])));
    let out = run(&Scripted::new(script));
    assert!(
        out.problems.iter().any(|p| p.is_blind()),
        "{:?}",
        out.problems
    );
    assert!(!out.healthy(out.notices.len()));
}

/// X-DELTA-NODE8-3: a conditions text a NODE wrote that does not read is a note, never a `/fail`: any node token can write
/// any node's row, so a hostile or a broken text held the dead-man switch at `/fail` for as long as it liked, and a
/// watcher that died later was announced by nothing. The line names the node; its firewall, time and DNS rules look at
/// its default conditions meanwhile.
#[test]
fn x_delta_node8_3_a_node_written_conditions_text_that_does_not_read_is_a_note_and_no_fail() {
    // the node's conditions that do not read: its firewall, time and DNS rules look at its default conditions
    let mut script = cluster(&[], int(0), text(""));
    script.retain(|(needle, _)| *needle != "as db_now from node_status");
    script.push((
        "as db_now from node_status",
        Say::Rows(
            vec![
                "node_id",
                "reported_at",
                "ready",
                "missing_pieces",
                "failed_disks",
                "conditions",
                "db_now",
            ],
            (1..=3)
                .map(|id| {
                    vec![
                        int(id),
                        int(NOW - 10),
                        int(1),
                        int(0),
                        text(""),
                        text(if id == 2 { "not json" } else { "{}" }),
                        int(NOW),
                    ]
                })
                .collect(),
        ),
    ));
    let out = run(&Scripted::new(script));
    assert!(
        out.problems
            .iter()
            .any(|p| !p.is_blind() && p.text.contains("node 2: its conditions do not read")),
        "{:?}",
        out.problems
    );
    assert!(
        out.healthy(out.notices.len()),
        "a node's own text cannot hold the dead-man at /fail: {:?}",
        out.problems
    );
}

/// X-DELTA-NODE6-1: the mutes and silences this build cannot read (a label of a newer azctl) hold back
/// nothing: their pages notify. They are notes, so a rolled-back Worker beside a newer azctl is no `/fail`
/// for as long as the silence lasts; the bookkeeping write that failed is blind.
#[test]
fn x_delta_node6_1_a_mute_or_silence_of_a_newer_azctl_is_a_note_and_a_failed_upkeep_is_blind() {
    let silences = Say::Rows(
        SILENCE_COLS.to_vec(),
        vec![vec![
            int(5),
            text(r#"["no-such-label=3"]"#),
            int(NOW - 60),
            int(NOW + 3600),
            text("x"),
            text("y"),
        ]],
    );
    let mutes = Say::Rows(
        vec!["class", "node_id", "block_id", "until"],
        vec![vec![
            text("a-class-of-a-newer-watcher"),
            null(),
            null(),
            int(NOW + 3600),
        ]],
    );
    let out = run(&Scripted::new(vec![
        ("select id, matchers", silences),
        ("select class, node_id", mutes),
    ]));
    let unread: Vec<&Problem> = out
        .problems
        .iter()
        .filter(|p| p.text.contains("cannot be read here"))
        .collect();
    assert_eq!(unread.len(), 2, "{:?}", out.problems);
    assert!(unread.iter().all(|p| p.kind == alerts::ProblemKind::Note));
    assert!(out.healthy(out.notices.len()), "{:?}", out.problems);
    // the watcher's own bookkeeping that cannot be written: blind
    let out = run(&Scripted::new(vec![(
        "insert or replace into service_status",
        Say::Fails("database is locked"),
    )]));
    assert!(
        out.problems
            .iter()
            .any(|p| p.is_blind() && p.text.contains("watcher upkeep")),
        "{:?}",
        out.problems
    );
    assert!(!out.healthy(out.notices.len()));
}

/// X-DELTA-NODE8-6: a page the operator closes by hand is stamped by the control database's clock, the one the rows of
/// `pages` are written and read on (the STAMPS registry names the Worker's clock for `resolved_at`), never by the
/// operator's computer: the statement carries no stamp of the caller's, only the page's id; the watcher's own step
/// carries its `now`.
#[test]
fn x_delta_node8_6_a_page_closed_by_hand_is_stamped_by_the_database_clock() {
    let by_hand = crate::watcher::resolve_by_hand_stmt(7);
    assert!(
        by_hand.sql.contains(crate::control::DB_NOW_SQL)
            && by_hand.sql.contains("resolved_at is null"),
        "{}",
        by_hand.sql
    );
    assert_eq!(
        by_hand.args.len(),
        1,
        "only the page's id: no clock of the caller"
    );
    let by_worker = crate::watcher::resolve_stmt(7, crate::units::UnixSecs::new(1_000));
    assert!(
        !by_worker.sql.contains(crate::control::DB_NOW_SQL),
        "{}",
        by_worker.sql
    );
    assert_eq!(by_worker.args.len(), 2, "its stamp and the page");
}

// ---- X-DELTA-NODE6-8: a page of a class this build does not know, told by its stored words --------------

/// The columns of a page row with its severity.
const PAGE_COLS_SEV: [&str; 13] = [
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
    "severity",
];

/// An open page of `class` for node 7 with the words and the severity its opener stored (`delivered_at` when its
/// notice went out).
fn stored_page(
    key: &str,
    class: &str,
    message: &str,
    severity: Option<&str>,
    delivered_at: Option<i64>,
) -> Vec<J> {
    vec![
        int(7),
        int(0),
        text(key),
        text(message),
        int(NOW - 3600),
        null(),
        int(i64::from(delivered_at.is_some())),
        text(class),
        int(7),
        delivered_at.map_or_else(null, int),
        null(),
        null(),
        severity.map_or_else(null, text),
    ]
}

/// X-DELTA-NODE6-8, scenario (b) of the finding: a newer watcher opened a critical page of a new class and its channel
/// was down; the Worker is rolled back before the retry. The old watcher sent no notice - it believed it had no words
/// for the class - and the operator heard `/fail` alone. The page row stores the words and the severity: the run
/// sends the notice with them, at the stored severity, and the dead-man switch hears "fine" once it went out.
#[test]
fn x_delta_node6_8_a_rolled_back_watcher_tells_a_critical_page_of_a_new_class_by_its_stored_words()
{
    let words = "Azlin critical: node 7 (block 2) lost its disk controller. Open AzCtl.";
    let page = |delivered_at: Option<i64>| {
        (
            PAGES,
            Say::Rows(
                PAGE_COLS_SEV.to_vec(),
                vec![stored_page(
                    "zz-newer:n7",
                    "zz-newer",
                    words,
                    Some("critical"),
                    delivered_at,
                )],
            ),
        )
    };
    let out = run(&Scripted::new(vec![page(None)]));
    assert_eq!(out.notices.len(), 1, "{:?}", out.notices);
    let n = &out.notices[0];
    assert_eq!(
        n.text,
        format!("{words} (class zz-newer, which this watcher does not know)")
    );
    assert_eq!(n.severity(), Severity::Critical);
    assert_eq!(n.page, Some(7));
    assert!(
        out.resolved.is_empty(),
        "an unknown page is never resolved: {:?}",
        out.resolved
    );
    // the page is a note, so what is told is all the run owes: told, fine; not told, a `/fail`
    assert!(
        out.problems.iter().all(|p| !p.is_blind()),
        "{:?}",
        out.problems
    );
    assert!(out.healthy(1));
    assert!(!out.healthy(0), "a notice no channel took");
    // once delivered it is not told again
    let told = run(&Scripted::new(vec![page(Some(NOW - 600))]));
    assert!(told.notices.is_empty(), "{:?}", told.notices);
    assert!(told.healthy(0));
}

/// X-DELTA-NODE6-8: a row of an unknown class whose words do not read (an empty text) cannot be told by anything:
/// that is a rule that could not look, and the dead-man switch hears it.
#[test]
fn x_delta_node6_8_a_page_of_an_unknown_class_whose_words_do_not_read_is_blind_and_a_fail() {
    for message in ["", "   "] {
        let page = (
            PAGES,
            Say::Rows(
                PAGE_COLS_SEV.to_vec(),
                vec![stored_page(
                    "zz-newer:n7",
                    "zz-newer",
                    message,
                    Some("critical"),
                    None,
                )],
            ),
        );
        let out = run(&Scripted::new(vec![page]));
        assert!(out.notices.is_empty(), "{:?}", out.notices);
        assert!(
            out.problems
                .iter()
                .any(|p| p.is_blind() && p.text.contains("its words do not read")),
            "{:?}",
            out.problems
        );
        assert!(!out.healthy(0));
    }
}

// ---- X-DELTA-NODE6-9: the late-payment page carries the count and is told again for a new late payment ------

/// The statement's answer for `n` late payments, the oldest booked on the day `oldest` and the newest event
/// `newest`.
fn late(n: i64, oldest: i64, newest: i64) -> Say {
    Say::Rows(
        vec!["n", "oldest_at", "newest"],
        vec![vec![int(n), int(oldest), int(newest)]],
    )
}

/// The memory of the last run: the newest late payment it saw.
fn late_mark(newest: i64) -> (&'static str, Say) {
    (
        "from alert_marks",
        Say::Rows(
            vec!["key", "tag", "value", "at"],
            vec![vec![
                text(crate::alerts::LATE_MARK),
                text(""),
                int(newest),
                int(NOW - 600),
            ]],
        ),
    )
}

/// X-DELTA-NODE6-9 through the run: the page of the first late payment is open and was told. The run that finds a
/// late payment booked since (a higher newest id than the mark of the last run) tells the page again - the page is
/// set back to undelivered, and the notice carries the count and the age of the oldest - and the same newest
/// tells nothing. The first late payment hid every later one: a delivered, open page never notifies again.
#[test]
fn x_delta_node6_9_the_run_tells_a_delivered_open_page_again_for_a_new_late_payment_with_the_count()
{
    let page = (
        PAGES,
        Say::Rows(
            PAGE_COLS.to_vec(),
            vec![open_page(7, "late-payment", Some("late-payment"))],
        ),
    );
    let retold = |db: &Scripted| {
        db.statements()
            .iter()
            .any(|s| s.starts_with("update pages set delivered = 0"))
    };
    // the same newest as the last run saw: nothing to tell, the page stays as it was
    let db = Scripted::new(vec![
        (LATE, late(2, NOW - 2 * DAY, 20)),
        late_mark(20),
        page.clone(),
    ]);
    let quiet = run(&db);
    assert!(quiet.notices.is_empty(), "{:?}", quiet.notices);
    assert!(!retold(&db), "{:?}", db.statements());
    // a higher one: told again, with the count and the age
    let db = Scripted::new(vec![
        (LATE, late(2, NOW - 2 * DAY, 21)),
        late_mark(20),
        page.clone(),
    ]);
    let out = run(&db);
    assert!(retold(&db), "{:?}", db.statements());
    assert_eq!(out.notices.len(), 1, "{:?}", out.notices);
    assert_eq!(
        out.notices[0].text,
        "Azlin warning: 2 late payments, the oldest 2 days: refund or serve them. Open AzCtl."
    );
    assert_eq!(out.notices[0].page, Some(7));
    assert!(out.resolved.is_empty() && out.opened.is_empty());
    // the mark moves on with the run, so the next one does not tell it a third time
    assert!(
        db.statements()
            .iter()
            .any(|s| s.starts_with("insert or replace into alert_marks")),
        "{:?}",
        db.statements()
    );
    // the first look (no mark yet) only remembers
    let db = Scripted::new(vec![(LATE, late(2, NOW - 2 * DAY, 21)), page]);
    let first = run(&db);
    assert!(first.notices.is_empty() && !retold(&db));
}

/// X-DELTA-NODE6-9: a page that is not open yet opens with the count in its first notice, too.
#[test]
fn x_delta_node6_9_the_opening_notice_of_the_page_carries_the_count() {
    let out = run(&Scripted::new(vec![(LATE, late(3, NOW - 3 * DAY, 30))]));
    assert_eq!(keys(&out.opened), vec!["late-payment".to_string()]);
    let said: Vec<&str> = out
        .notices
        .iter()
        .filter(|n| n.class == Class::LatePayment)
        .map(|n| n.text.as_str())
        .collect();
    assert_eq!(
        said,
        vec![
            "Azlin warning: 3 late payments, the oldest 3 days: refund or serve them. Open AzCtl."
        ]
    );
}
