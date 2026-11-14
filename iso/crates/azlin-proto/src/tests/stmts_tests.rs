//! The rows more than one crate writes (REVIEW-AZCTL-2026-10 D6-D8): each builder writes the row
//! the hand-written statement it replaces wrote. `row` reads a statement the way the database
//! does: the table, its columns, and the values with every `?` / `?N` bound and every literal
//! taken as it is.

use crate::args;
use crate::hrana::{Stmt, Value};
use crate::stmts;

fn row(st: &Stmt) -> (String, Vec<String>, Vec<Value>) {
    let sql = st.sql.as_str();
    let into = sql.find("into ").unwrap() + 5;
    let open = sql[into..].find('(').unwrap() + into;
    let close = sql[open..].find(')').unwrap() + open;
    let table = sql[into..open].trim().to_string();
    let cols = sql[open + 1..close]
        .split(',')
        .map(|c| c.trim().to_string())
        .collect();
    let v = sql.find("values(").unwrap() + 7;
    let end = sql.rfind(')').unwrap();
    let mut next = st.args.iter();
    let values = sql[v..end]
        .split(',')
        .map(|p| {
            let p = p.trim();
            if let Some(n) = p.strip_prefix('?') {
                if n.is_empty() {
                    next.next().cloned().unwrap()
                } else {
                    st.args[n.parse::<usize>().unwrap() - 1].clone()
                }
            } else if p == "null" {
                Value::Null
            } else if let Some(t) = p.strip_prefix('\'') {
                Value::Text(t.trim_end_matches('\'').to_string())
            } else {
                Value::Integer(p.parse().unwrap())
            }
        })
        .collect();
    (table, cols, values)
}

#[test]
fn a_node_event_row_is_the_one_the_node_and_the_token_server_wrote() {
    // azinit/src/s3d/status.rs
    let node = Stmt::new(
        "insert into node_events(node_id, at, level, kind, message, count) values(?1,?2,?3,?4,?5,?6)",
        args![7i64, 1_000i64, "warn", "slow_disk", "sda: 900 ms", 3i64],
    );
    assert_eq!(
        row(&stmts::node_event(
            7,
            1_000,
            "warn",
            "slow_disk",
            "sda: 900 ms",
            3
        )),
        row(&node)
    );
    // azlin-token/src/drives.rs (the control plane's own event, node 0)
    let msg = "drive d_x: recovery-key lockdown pending 48 h";
    let token = Stmt::new(
        "insert into node_events(node_id, at, level, kind, message, count) values(0, ?, 'warn', 'lockdown_pending', ?, 1)",
        args![1_000i64, msg],
    );
    assert_eq!(
        row(&stmts::node_event(
            0,
            1_000,
            "warn",
            "lockdown_pending",
            msg,
            1
        )),
        row(&token)
    );
}

#[test]
fn a_lockdown_log_row_is_the_one_every_writer_wrote() {
    let t = 1_000i64;
    let cases = [
        (
            Stmt::new("insert into lockdown_log(drive, at, action, authorized_by, detail) values(?,?,'ban',?,?)", args!["d_x", t, "ctl", "spam"]),
            crate::private::stmts::lockdown_log("d_x", t, "ban", "ctl", Some("spam")),
        ),
        (
            Stmt::new("insert into lockdown_log(drive, at, action, authorized_by, detail) values(?,?,'unban',?,null)", args!["d_x", t, "ctl"]),
            crate::private::stmts::lockdown_log("d_x", t, "unban", "ctl", None),
        ),
        (
            Stmt::new("insert into lockdown_log(drive, at, action, authorized_by, detail) values(?,?,'ban_locked','ban',?)", args!["d_x", t, "after 72 h"]),
            crate::private::stmts::lockdown_log("d_x", t, "ban_locked", "ban", Some("after 72 h")),
        ),
        (
            Stmt::new("insert into lockdown_log(drive, at, action, authorized_by, detail) values(?,?,'lockdown_completed','recovery',null)", args!["d_x", t]),
            crate::private::stmts::lockdown_log("d_x", t, "lockdown_completed", "recovery", None),
        ),
        (
            Stmt::new("insert into lockdown_log(drive, at, action, authorized_by, detail) values(?,?,?,?,?)", args!["d_x", t, "lockdown", "m1", "fam"]),
            crate::private::stmts::lockdown_log("d_x", t, "lockdown", "m1", Some("fam")),
        ),
    ];
    for (old, new) in cases {
        assert_eq!(row(&new), row(&old), "{}", old.sql);
    }
}

#[test]
fn a_payment_event_without_money_is_the_one_both_writers_wrote() {
    let day = 86_400i64;
    // azctl/src/ctl/cash.rs (a rejected cash checkout)
    let ctl = Stmt::new(
        "insert into payment_events(at, checkout_id, kind, amount_cents, reason) values(?, ?, ?, 0, ?)",
        args![day, "ck_1", "cash_rejected", "no money arrived"],
    );
    assert_eq!(
        row(&crate::private::stmts::payment_without_money(
            day,
            "ck_1",
            "cash_rejected",
            "no money arrived"
        )),
        row(&ctl)
    );
    // azlin-token/src/payments.rs (a declined checkout)
    let token = Stmt::new(
        "insert into payment_events(at, checkout_id, kind, amount_cents, reason) values(?,?,'declined',0,?)",
        args![day, "ck_1", "mandate stopped"],
    );
    assert_eq!(
        row(&crate::private::stmts::payment_without_money(
            day,
            "ck_1",
            "declined",
            "mandate stopped"
        )),
        row(&token)
    );
}

#[test]
fn a_long_lived_key_row_is_the_one_ctl_and_the_token_server_wrote() {
    use crate::master::AccessKeyFields;
    let f = AccessKeyFields {
        id: "AKLL1",
        bucket: "d-x",
        perms: "rw",
        created_at: 10,
        expires_at: 20,
        secret_sealed: "c2VhbGVk",
    };
    // azctl/src/ctl/control.rs (key create) and azlin-token/src/drives.rs (a drive's own key)
    let ctl = Stmt::new(
        "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at, sig) values(?,?,?,?,?,?,?)",
        args!["AKLL1", "d-x", "c2VhbGVk", "rw", 10i64, 20i64, Some("sig1")],
    );
    assert_eq!(row(&stmts::access_key(&f, Some("sig1"))), row(&ctl));
    let token = Stmt::new(
        "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at, sig) values(?,?,?,'rw',?,?,?)",
        args!["AKLL1", "d-x", "c2VhbGVk", 10i64, 20i64, "sig1"],
    );
    assert_eq!(row(&stmts::access_key(&f, Some("sig1"))), row(&token));
    let unsigned = Stmt::new(
        "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at, sig) values(?,?,?,?,?,?,?)",
        args!["AKLL1", "d-x", "c2VhbGVk", "rw", 10i64, 20i64, None::<String>],
    );
    assert_eq!(row(&stmts::access_key(&f, None)), row(&unsigned));
}

/// REVIEW28 P1-TS5: the statement a node writes its events with cuts a long message as
/// `node_event` does, and the row it compares and writes is the cut one. The bound was tested on
/// `node_event` alone; `node_event_once`, which the node calls, wrote the message whole - a row
/// without a bound, the page that failed for good. Sent again, the same long message is the same
/// row (the cut text is what the not-exists compares).
#[test]
fn p1_ts5_the_nodes_event_statement_cuts_a_long_message_too() {
    let long = "ä".repeat(10_000);
    let at = crate::units::UnixSecs::<crate::units::NodeClock>::new(100);
    let st = stmts::node_event_once(3, at, "error", "restore_failed", &long, 1);
    // ?1..?6: node, time, level, kind, message, count
    let Value::Text(held) = &st.args[4] else {
        panic!("{:?}", st.args)
    };
    assert!(
        held.len() <= stmts::EVENT_MESSAGE_MAX.to_usize(),
        "{}",
        held.len()
    );
    assert!(held.len() > 1000, "most of it kept");
    assert!(held.ends_with("(cut)"), "{held}");
    let again = stmts::node_event_once(3, at, "error", "restore_failed", &long, 1);
    assert_eq!(st.args, again.args, "the same message is the same row");
    let short = stmts::node_event_once(3, at, "info", "k", "as it is", 1);
    assert_eq!(short.args[4], Value::Text("as it is".into()));
}

/// ARCH27 K8 PATTERN (row LIMITs against sqld's 10 MB answer): a `node_events` message was
/// stored whole, so a page of rows read by count (the compaction's, `azctl logs`) could pass
/// the answer limit and fail every time. A message is cut to EVENT_MESSAGE_MAX at a character
/// boundary; a page of 1,000 such rows, every byte escaped twice, stays under half the limit.
#[test]
fn k8_an_event_message_is_cut_to_its_bound_and_a_page_of_them_fits_the_answer() {
    let long = "ä".repeat(10_000);
    let st = stmts::node_event(3, 100, "error", "restore_failed", &long, 1);
    let (_, _, vals) = row(&st);
    let Value::Text(held) = &vals[4] else {
        panic!("{vals:?}")
    };
    assert!(
        held.len() <= stmts::EVENT_MESSAGE_MAX.to_usize(),
        "{}",
        held.len()
    );
    assert!(held.len() > 1000, "most of it kept");
    assert!(held.ends_with("(cut)"), "{held}");
    assert!(held.starts_with("ää"));
    let short = stmts::node_event(3, 100, "info", "k", "as it is", 1);
    assert_eq!(row(&short).2[4], Value::Text("as it is".into()));
    let page = 1000 * (2 * stmts::EVENT_MESSAGE_MAX.get() + 256);
    assert!(
        page < crate::release::SQLD_MAX_RESPONSE_BYTES.to_usize() as u64 / 2,
        "{page}"
    );
}
